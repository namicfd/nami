# Plan M2: 1D Euler

## Goal

M2 is the third equation system of ADR-0035's roadmap, and the first system of conservation
laws. Its row in `docs/ARCHITECTURE.md` § 2 reads "A system: equation of state, HLLE and HLLC,
Toro's tests 1–5, Sod, Shu–Osher", and ADR-0042, point 2, names its anchor: Toro's tables. M2
adds:

- the Euler equations of gas dynamics as an equation system (ADR-0037, point 4: a new
  implementation of an existing extension point, so no ADR), with the γ-law equation of state,
  whose interface ADR-0037, point 2, leaves to this plan (open question 2);
- states asserted admissible, with density and pressure positive and no floor (`TIGER_STYLE.md`,
  Physical admissibility);
- guaranteed bounds on the Riemann fan, as ADR-0036, point 2, asks, for M0's LLF and M0b's
  HLLE, and the HLLC solver, which is written per system (ADR-0037, point 2);
- the outflow boundary, which M1 left to M2 (the M1 plan, decision 2), and the dispatch of
  boundaries per face that ADR-0037, point 2, describes;
- Euler's references: its contract and the generic checks on it, Toro's exact Riemann solver
  anchored to his tables, exact cell averages of Riemann problems and of smooth waves, and the
  checks against them (ADR-0007);
- the combinations that the configuration can select, each run against its row, and an example
  problem whose canonical problems join the determinism hash;
- `pow` and `cos` in `kernels::math` (`m2-math`). The decision on `sqrt` that ADR-0043
  (Consequences) leaves open is deferred to M4 (open question 1).

M2 reuses M0's donor cell and LLF and M0b's PLM with its three limiters, HLLE and SSP
Runge–Kutta integrators, which are generic over the system (ADR-0037), and M1's signed range of
signal speeds per state (`m1-signed-speeds`). It stays 1D along x, y or z, on one Cartesian
block that covers the unit cube.

"Open questions", at the end, holds the six questions that this plan asked the code owner, each
with its options. All six are decided as the plan recommended, and the plan is written to those
decisions.

**Out of scope:**

- isothermal gas, passive scalars and every source term. ADR-0035, point 4, lists them as core
  physics, but M2's row names none of them; source terms come with M3, and isothermal gas is part
  of open question 2;
- positivity mechanisms: first-order flux correction, the Zhang–Shu limiter and floors (open
  question 3);
- reflecting and user-inflow boundaries. No M2 problem needs a wall; Woodward and Colella's
  blast waves (ADR-0042, point 5) need two, and come with the first plan that runs them;
- Roe's solver, and an exact Riemann solver in `kernels`: `docs/ARCHITECTURE.md` § 3.1 lists Roe
  among the later solvers, and ADR-0036, point 1, exact solvers for advection and Burgers only.
  The exact solver for Euler lives in `reference`;
- characteristic reconstruction with its eigenvector trait, and PPM, which ADR-0036, point 1,
  lists and no M2 problem needs, so they come with a later plan; and VL2, which the M0b plan
  (open question 1) leaves for M5;
- the benchmark-regression tier for Shu–Osher, reference data from `PyClaw` (ADR-0007, point 3),
  and with it the Python toolchain in `tools/` (open question 5);
- speed against Athena++, which `docs/ARCHITECTURE.md` § 2 puts in M4. M4 also takes the
  decision that open question 1 defers.

Toro's *Riemann Solvers and Numerical Methods for Fluid Dynamics*, 3rd ed. (2009), is "Toro"
below, and LeVeque's *Finite Volume Methods for Hyperbolic Problems* (2002) is FVM, as in the M1
plan. Their section and table numbers, and the numbers quoted from them below, are from memory:
each session checks the ones it uses against the source, as ADR-0007 asks for Toro's tables.

## Numerics

- **The system.** ∂U/∂t + ∂F(U)/∂x = 0 along the face normal, with U = (ρ, ρu, ρv, ρw, E) and
  F = (ρu, ρu² + p, ρuv, ρuw, u(E + p)), where u is the normal velocity and v, w the transverse
  ones (Toro § 1.1, § 3.1). The 3D data model holds all five variables (`docs/ARCHITECTURE.md`
  § 2). The primitive state is (ρ, u, v, w, p), as § 4(a)'s
  `EulerPrimitive { density, velocity: [f64; 3], pressure }`. The face frame permutes the
  velocity and the momentum, normal first and the transverse components in cyclic order
  (ADR-0037, point 3); ρ, p and E stay as they are.
- **The equation of state** is the γ-law: E = p/(γ − 1) + ½ρ|v|². γ is the system's one
  parameter, spelt out in the configuration as `euler.gamma`, with no default. The fan bounds
  below are proven for γ in (1, 5/3] (Guermond and Popov 2016), so Euler's parameters assert
  that range (`m2-euler`), and the example's problem refuses another γ as a configuration error
  that names the key and the range (`m2-example`). There is no separate trait for the equation
  of state (open question 2).
- **Admissible states** have ρ > 0 and p > 0, both finite. Nothing raises a density or a
  pressure: a state that leaves the admissible set stops the run (`TIGER_STYLE.md`, Physical
  admissibility; `docs/ARCHITECTURE.md` § 3.2).
  - The conversions check it per cell with `debug_assert!`, and in every build once per row
    (ADR-20261215-1518): the solver folds each converted cell's admissibility into a flag that
    its conversion loop asserts once per row.
  - The face states need no check of their own in LLF and HLLE, so `kernels::riemann` does not
    change. Donor cell's face states are the cells, and PLM's limited face values lie between
    the neighbouring averages up to an ulp (the M0b plan, Rules that bite), so they are
    positive where the cells are. A state that slipped through anyway with one of ρ and p
    negative gives c² < 0, which `math::sqrt` refuses: it asserts a non-negative argument on
    every call, and so does `math::pow` a positive base. If M4 makes those domain checks
    `debug_assert!`s (open question 1), the square root is a NaN instead, which LLF's and
    HLLE's flag (finite bounds) and the update's check of its flux rows catch. HLLC,
    written for Euler, checks its face states in its own flag (below).
  - So the solver can ask for it, admissibility is a small trait of its own beside
    `WaveSpeedBounds`, a part of the equation-system extension point as
    `docs/ARCHITECTURE.md` § 4(b) splits it, not a new one. Every system that the solver runs
    implements it, with no default method: advection and Burgers, where every finite state is
    admissible (`m2-euler`), and the test system `Scaled` (`m2-combinations`, when the solver's
    bound asks for it).
  - The per-block backstop at the start of each step refuses a state that is not admissible,
    as it refuses one that is not finite today, with a `StepError` that names the block, the
    cell and the variable.
- **|v|² in an order that no permutation changes.** Both conversions sum the three squared
  velocity components smallest first (ADR-0042, point 4), with `math::min` and `math::max`, so
  that the rotation check holds bitwise when the transverse velocities are not zero.
- **Signal speeds.** c = √(γp/ρ). A state's signed range is [u − c, u + c]
  (`WaveSpeedBounds::signal_range`, from `m1-signed-speeds`), and `signal_speed_max` is |u| + c.
- **Bounds on the fan.** ADR-0036, point 2, and `docs/ARCHITECTURE.md` § 3.2 and § 4(b) ask
  for guaranteed bounds, and the first two cite Guermond and Popov (2016; J. Comput. Phys.
  321, 908, the plan's reference, which the session checks). Their
  bound, with z = (γ − 1)/(2γ): the two-rarefaction pressure

  p̂ = ((c_L + c_R − ½(γ − 1)(u_R − u_L)) / (c_L p_L^(−z) + c_R p_R^(−z)))^(1/z),

  taken as 0 where its numerator is not positive (the fan then opens a vacuum), is at least the
  star pressure p* for 1 < γ ≤ 5/3, and then

  λ⁻ = u_L − c_L √(1 + (γ + 1)/(2γ) · (p̂ − p_L)₊ / p_L),
  λ⁺ = u_R + c_R √(1 + (γ + 1)/(2γ) · (p̂ − p_R)₊ / p_R)

  bound every wave of the fan. The common estimates, Davis's and Einfeldt's Roe-averaged
  speeds, are not guaranteed bounds: they miss a shock on some data (Toro, Müller and Siviglia,
  *Bounds for wave speeds in the Riemann problem*, 2020, arXiv:2005.04898, tables 5 and 6). The
  session that writes them checks Guermond and Popov's statements, the range of γ included.
  - **Widened to hold both states' ranges.** `m1-signed-speeds` makes LLF and HLLE check that
    the fan holds each state's range. The physical fan need not: where two streams collide
    fast, the right state's u_R − c_R lies far left of the left shock, which moves into the
    slower post-shock gas. So Euler's bounds are lower = min(λ⁻, u_R − c_R) and
    upper = max(λ⁺, u_L + c_L). They stay guaranteed bounds, and are wider than the fan only
    there.
  - **Cost:** four functions of `libm` per face (`log`, `expm1`, `log1p` and `expm1` again), or
    two where p̂ is at most both pressures, and up to eight square roots: two for the factors, four
    for the bounds on the sound speeds and two for both states' ranges. The speed comparison of
    M4 measures it; this plan changes no ADR to save it.
  - **Rounding.** The bounds are guaranteed in `f64` (ADR-0036, point 2; #1223), for every γ in
    (1, 5/3] and every two admissible states. The published form of p̂ multiplies a rounding error
    by 2γ/(γ − 1), so `kernels::euler` computes p̂ relative to the lower pressure with `log1p`
    and `expm1`, whose error does not grow as γ → 1, and rounds every operation away from the fan by
    one `f64`, and every function of `libm` by two. The module doc of `kernels::euler::fan` has the
    proof, which assumes that `log`, `log1p` and `expm1` of the pinned `libm` are within one unit in
    the last place, and the size of the margin: about 3 · 10⁻¹⁵ for Sod's problem. A test holds
    the bounds to exact solutions in 100-digit arithmetic. `m1-signed-speeds`' check that the fan
    holds both states' ranges compares computed values, and holds bitwise: for the other state's
    range because `min` and `max` return one of their computed arguments, and for the bound's own
    state because rounding is monotone and the bound is computed as the range is, but rounded
    outward and with a factor of at least 1.
  - **Overflow.** Where two streams collide so fast that p̂ is too large for an `f64`, or where γp
    or γp/ρ is near an end of the range of `f64` or the pressures are so far apart that rounding
    leaves no finite bound, the bounds are `SignalSpeeds::UNBOUNDED`, LLF, HLLE and HLLC return
    a false flag, and the row's assertion stops the run with a message that names the cell and
    the possible causes.
- **LLF and HLLE on Euler** are M0's and M0b's generic solvers over these bounds. Euler is the
  first system whose fan has waves in both directions at once in M2's problems, so HLLE's
  b⁺b⁻ term acts in every Riemann problem, not only at a transonic face as in M1.
- **HLLC** (Toro, Spruce and Speares 1994; Toro § 10.4–10.6; Batten et al. 1997 for the contact
  speed). S_L and S_R are the bounds above, and

  S* = (p_R − p_L + ρ_L u_L (S_L − u_L) − ρ_R u_R (S_R − u_R))
       / (ρ_L (S_L − u_L) − ρ_R (S_R − u_R)).

  The star states are ρ_K (S_K − u_K)/(S_K − S*) times (1, S*, v_K, w_K,
  E_K/ρ_K + (S* − u_K)(S* + p_K/(ρ_K (S_K − u_K)))) for K = L, R, and the flux is F_L,
  F_L + S_L (U*_L − U_L), F_R + S_R (U*_R − U_R) or F_R as 0 lies left of S_L, between S_L and
  S*, between S* and S_R, or right of S_R. The transverse velocities jump only at the contact.
  In exact arithmetic S* = u on an isolated contact or shear, so HLLC gives a stationary one its
  exact flux, which HLLE smears, and a moving one the upwind flux, which smears it as donor
  cell's upwinding does. In floating point S* need not equal u, nor the star states the face
  states, bitwise (ρ_K · (E_K/ρ_K) need not give E_K back), so only data shown to give S* = u
  and U*_K = U_K bitwise has that flux bitwise.
  - **Its checks per face,** folded into its flag: the face states admissible,
    S_L ≤ S* ≤ S_R, and both star densities positive.
  - **At S* = 0** both star fluxes are right in exact arithmetic but round differently. The
    case is defined so that the mirror check holds bitwise, as M0b defines HLLE's degenerate
    fan.
- **Mirror symmetry.** If (ρ, u, v, w, p)(x, t) solves the Euler equations, so does
  (ρ, −u, v, w, p)(1 − x, t). Euler's mirror check reflects the data about x = ½ and negates the
  normal velocity, and expects the reflected averages bitwise. So every solver and the fan
  bounds are written symmetric under (left, right, u) → (right, left, −u), as M0b writes each
  limiter.
- **Time step and Courant limits.** Δt = ν Δx / s with s the largest |ū| + c over the cells, as
  the solver already computes it from `signal_speed_max`. A strong shock outruns the
  characteristics ahead of it, so at its face the fan bound can exceed every cell's |u| + c and
  the face's Courant number can exceed ν; Athena++ takes the same step. Euler's rows claim no
  TVD and no monotonicity, which are properties of scalar laws: the exact solution of Toro's
  test 5 leaves the range of its initial densities. The rows' Courant limits are derived on the
  linearised system (`m2-reference-rows`), where the fan bounds tend to |u| + c. The references
  run at ν = 0.45, as M0b's and M1's do.
- **Outflow** fills the ghost cells of a face with copies of the interior cell next to it, every
  variable: zero gradient (FVM § 7.2). Where the flow leaves faster than sound it is exact;
  elsewhere it reflects a little, which the outflow check bounds (The references).
  - **Per face.** `mesh.boundary`, which `outputs-checkpoint` adds with the one value
    `periodic`, gains `outflow`. Init turns it into a boundary per face of the block, and each
    stage fills the ghost cells of each face with a `match` on that face's boundary, never per
    cell (ADR-0037, point 2). In M2 the one key sets every face; a key per face comes with the
    first problem that needs two kinds.
  - **Per combination.** Each combination declares the boundaries its row lists, as it copies
    its Courant limit, and init refuses another, naming the key, the combination and the
    allowed values. Advection's and Burgers' rows list only `periodic`, so their runs stay
    periodic.

## The references

### Problems

Every problem has γ = 7/5. The Riemann problems are on [0, 1] with outflow boundaries, and run to
the time given, before any wave reaches a boundary; the outflow check runs Sod and its mirror
image longer (Checks). The smooth waves are periodic.

| Problem | Left: ρ, u, p | Right: ρ, u, p | x₀ | t | What it has |
|---|---|---|---|---|---|
| Toro 1 (Sod) | 1, 0, 1 | 0.125, 0, 0.1 | ½ | 0.25 | a rarefaction, a contact and a shock |
| Toro 2 (123) | 1, −2, 0.4 | 1, 2, 0.4 | ½ | 0.15 | two strong rarefactions and a near vacuum |
| Toro 3 | 1, 0, 1000 | 1, 0, 0.01 | ½ | 0.012 | a strong shock and a contact close behind it |
| Toro 4 | 1, 0, 0.01 | 1, 0, 100 | ½ | 0.035 | a strong shock moving left |
| Toro 5 | 5.99924, 19.5975, 460.894 | 5.99242, −6.19633, 46.0950 | ½ | 0.035 | the collision of tests 3's and 4's shocks |
| Sonic Sod | 1, 0.75, 1 | 0.125, 0, 0.1 | 0.3 | 0.2 | a sonic point in the rarefaction |
| Sheared Sod | Toro 1 | Toro 1 | ½ | 0.25 | Toro 1 with transverse velocities |

- **Toro's tests 1–5** are his Table 4.1, with the end times of his Chapter 4 figures. The
  sonic Sod is the first test of his Chapter 6, whose rarefaction holds a sonic point, where an
  entropy-violating solver leaves a glitch (Toro § 6.4). Lax's problem adds no wave pattern
  that these lack, and is left out.
- **The sheared Sod** gives v and w different dyadic values on each side, so that the face
  frame and HLLC's transverse states are exercised, and the rotation check sees transverse
  components that a wrong permutation would move. They jump only at the contact and change
  neither p* nor u*.
- **The entropy wave:** ρ₀ = 1 + ½ · 16x²(1 − x)², u = 1, p = 1 and v = w = 0. It is advected
  unchanged at speed u: the averages are M0's closed form, translated. In exact arithmetic every
  solver keeps u and p uniform. On these states U = (ρ, ρ, 0, 0, 5/2 + ½ρ) and
  F(U) = (ρ, ρ + 1, 0, 0, 7/2 + ½ρ) are affine in ρ with the same linear part. LLF's and HLLE's
  fluxes combine F_L and F_R with weights that sum to 1 and add a multiple of U_R − U_L, the same
  for all five variables, so a face's flux is (f, f + 1, 0, 0, 7/2 + ½f) with f its mass flux.
  HLLC has S* = 1 and U*_K = U_K, so it gives the upwind flux, which has that form too, and PLM on
  the primitive variables reconstructs u = p = 1 exactly. Each update then keeps ρu = ρ and
  E = 5/2 + ½ρ, which is u = 1 and p = 1, so the run is the advection of ρ, with each flux's
  dissipation on the contact field.
- **The shear wave:** the entropy wave with v₀ and w₀ two other dyadic multiples of M0's
  profile. Its exact solution is advected unchanged too, but the schemes are not: diffusing ρv
  and ρw turns kinetic energy into heat, so the discrete p and u leave 1, at first order for an
  order-1 scheme. It runs the transverse fields and their kinetic energy on a smooth problem, and
  gets measured ceilings only (Checks).
- **The isentropic simple wave** (open question 4): c₀ = 1 + a · 16x²(1 − x)² with a small a,
  such as 1/16, u₀ = 5(c₀ − 1), ρ₀ = c₀⁵ and p₀ = c₀⁷/γ, so that the entropy is uniform and the
  Riemann invariant u − 2c/(γ − 1) is −5 everywhere (Toro § 3.1; FVM § 13.8). Along the
  characteristics
  x = ξ + t(u₀(ξ) + c₀(ξ)), u and c keep their values. As for M1's smooth problem, the feet
  ξ solve that equation by bisection with a named iteration limit, and every integrand is a
  polynomial in ξ, so the averages need no `libm`. With a = 1/16, max(−(u₀ + c₀)′) is
  6 · 16/(3√3) / 16 ≈ 1.15, so the wave breaks at t ≈ 0.87; it runs to t = ¼.

**The anchor** (ADR-0007, point 3) is Toro's Table 4.3, the star pressure and velocity of tests
1–5 to the printed digits: p* = 0.30313, 0.00189, 460.894, 46.0950 and 1691.64; u* = 0.92745,
0, 19.5975, −6.19633 and 8.68975. The session checks them against the book. Tests 1–4 are
anchored as printed: `reference`'s star states from their data round to those digits. Test 5's
are not, because its data are themselves rounded: they are the right star state of test 3 and
the left star state of test 4, both shocks, to six digits, and Toro's p* and u* come from the
unrounded states. From the printed data the star state is p* = 1691.647, u* = 8.68977, which
rounds to neither; from the unrounded states it is 1691.6417 and 8.68975497, which round to the
table. So test 5's anchor is a chain of exact checks, with no tolerance: `reference`'s right star
state of test 3 and left star state of test 4 round to test 5's printed data, and the star state
solved from them rounds to the table's p* and u*. That u* lies 2.5 · 10⁻⁸ below a rounding
midpoint, so the chain needs the solves of tests 3 and 4 to about 10⁻⁹ relative, which Newton's
method run to convergence in f64 gives. The problem that the checks run is test 5 from
its printed data, as published, and its exact averages come from `reference`'s own solve of it.

### The exact Riemann solver

`reference::euler` solves the Riemann problem as Toro's Chapter 4 does. p* is the root of
f_L(p) + f_R(p) + u_R − u_L, where f_K is (p − p_K) √(A_K/(p + B_K)) for a shock and
2c_K/(γ − 1) · ((p/p_K)^z − 1) for a rarefaction (Toro § 4.2), found by Newton's method from a
positive guess, with a named iteration limit and an assertion that it converged (Toro § 4.3;
AGENTS.md, non-negotiable 1). The solution is sampled as in Toro § 4.5.

**Arithmetic only** (`thresholds.rs`'s module doc). The solver asserts γ = 7/5, where z = 1/7:

- (p/p_K)^z is a seventh root, and √ a square root, each found by an iteration with a named
  limit and an asserted convergence; the powers 1/z and 2/(γ − 1) are 7 and 5, which are
  products;
- inside a rarefaction fan, c is linear in x/t, ρ is proportional to c⁵ and p to c⁷, so the
  cell averages over a fan are integrals of polynomials, in closed form.

### Checks

What the generic checks become for Euler (`m2-reference-contract`):

- **finite, determinism and rotation,** as for advection and Burgers, with the velocity and the
  momentum permuted cyclically along y and z;
- **mirror:** reflect and negate the normal velocity (Numerics);
- **conservation** of each of the five totals. On a periodic run they keep their values. On an
  outflow run they change by t times the difference of the far states' fluxes while no signal
  of the scheme can have reached a boundary, and the check stops the run there. The scheme's
  signal runs ahead of the exact wave: a stage carries data one cell for donor cell and two for
  PLM. So the check takes at most ⌊far cells / cells that one step crosses over all its stages⌋
  steps. The far cells are those at an end that start in its far state, counted at the end that
  has fewer. The margins are derived for Euler's fluxes, as M1's are for Burgers';
- **admissible:** every average that a check reads has ρ > 0 and p > 0. It runs on every Euler
  row, as an invariant of ADR-0007's first tier, which lists positivity; no row can opt out of
  it;
- **the wave-speed bound and the step rule** of M1's stepped contract: in each step the bound
  the scheme used is at least the largest |ū| + c of the state the step starts from, and the
  step is ν Δx over it, up to round-off from both sides. `reference`'s square root, an
  iteration, enters those margins;
- **no maximum principle, total variation or entropy decay:** they are checks of scalar laws.
  A row of a system with more than one variable that claims `tvd` or `monotone` is refused by
  the mapping from properties to checks, with an `ERROR` line.

What the checks against the exact solutions test (`m2-reference-riemann`,
`m2-reference-smooth`), for every Euler row:

- **moved correctly** on every Riemann problem: the L1 distance to the exact averages, over the
  five variables, is at most a fraction of the initial data's, derived by separation as M0's
  `MOVED_CORRECTLY_RATIO` and M1's ratios are. A no-op has ratio 1;
- **the shock position** on the Riemann problems with an isolated shock: the integrals of ρ, ρu
  and E over a window round the shock, whose edges lie in constant states, each give its
  position, which a conservative, consistent scheme keeps at the Rankine–Hugoniot position up to
  the flux that leaks through the window's edges (as in M1, which has one variable). The
  position is checked from each of the three;
- **outflow:** Sod, and Sod mirrored about x = ½, each run past the times its shock and its
  rarefaction's head leave the domain. The L1 distance to the exact solution on the whole line,
  restricted to [0, 1], is at most a fraction derived by separation. Sod's shock leaves through
  the high face and the mirror's through the low face, so each face has a shock to pass.
  Reflecting ghost cells at one face reflect it, and fail on the run whose shock leaves there.
  Periodic ghost cells at one face, with outflow at the other, put the opposite end's state
  beside it from the first step, a jump that sends a wave in at t = 0, and fail on either run.
  This is outflow's own reference (ADR-0007, Rules for writing references);
- **order and error ceiling** on the smooth waves, at N = 64, 128 and 256, as
  ADR-20261215-2128 has it:
  - on the entropy wave, each order-1 ceiling is derived: the error of ρ obeys M0's modified
    equation with a diffusion coefficient set by the flux's dissipation on the contact field.
    On these states it is 1 + c for LLF and max(c, 1) for HLLE, with c the larger of the two
    face states' sound speeds (ρ₀ reaches 3/2, where c < u = 1, and there HLLE is upwind), and
    upwind's |u| = 1 for HLLC. For LLF and HLLE it varies with ρ, so the derivation carries
    ∂x(D(ρ) ∂xρ) in place of M0's constant D ∂²xρ. Each order-2 ceiling is measured from
    `reference`'s own PLM control with that row's flux (ADR-20261215-2128, rules 1 to 4), one
    per row. Rule 3's anchor is Fromm's scheme on the same wave, whose leading term the session
    derives with each flux's dissipation, as M0b did for advection. Where it cannot, the row has
    no rule-3 relative, and the PR says so;
  - on the shear wave and on the simple wave (open question 4), the observed order for every
    row and a measured ceiling for every order-2 row; no order-1 ceiling, since no derivation
    is known (on the shear wave the heating couples p and u back into v and w at first order)
    and ADR-20261215-2128 measures order-2 ceilings only.
- **No measured L1 ceiling and no rate bound on the Riemann problems** (open question 6).

## Rules that bite

- **Assertions (ADR-0004, ADR-0043).** Per-cell and per-face checks are `debug_assert!`, each
  also asserted once per row in every build (ADR-20261215-1518): admissibility in the solver's
  conversion loop, the fan's checks in the Riemann solvers' flag, and HLLC's own checks in its
  flag. The kernels call `math::sqrt`, `pow`, `min` and `max`, which keep their per-call
  `assert!`s, so M2's Euler face loops do not vectorise (`docs/research/layout-prototype.md`,
  findings 1 and 2). M4 decides that (open question 1); the row flags are what would cover
  per-call `debug_assert!`s, should it choose them.
- **No silent floors or clamps (AGENTS.md, non-negotiable 8).** No `max(p, ε)`, no reset of a
  density. A non-admissible state stops the run with a message that names its cell.
- **No allocation after init (ADR-0003).** `kernels` stays `no_std` without `alloc`. The pools and
  the scratch rows are sized from `Variables::COUNT`, so Euler's five variables need no new
  allocation, which `m2-combinations` asserts for every combination.
- **Determinism (ADR-0005).** Math only through `kernels::math`: `pow` and `cos` are new there.
  |v|² is summed smallest first. Mirror symmetry is bitwise, so each solver and the bounds are
  written symmetric (Numerics). The determinism hash gets one canonical problem per new
  component (`m2-example`).
- **`reference` uses arithmetic only** (`thresholds.rs`'s module doc): roots by iteration with
  named limits, γ = 7/5 only, and no Shu–Osher problem there, whose sine it could not evaluate
  (open question 5).
- **Tolerances only in `thresholds.rs`** (ADR-0042, point 7). Kernel tests compare bits.
- **One named type per combination.** Tidy's `combination-listed` rule and the listing test
  (`m1-combinations`) require it.
- **`reference`'s public items stay.** `reference-exact-public` (viewer plan) makes advection's
  exact averages public for the viewer's producers. `m2-reference-contract` may generalise the
  contract, but keeps those items, so that `producer-advection` keeps building.

## Sessions

`m2-reference-contract`, `m2-reference-riemann`, `m2-reference-smooth` and `m2-reference-rows`
are references (ADR-0007). Each is written by a session that claims no other task of this plan,
and each merges only with the maintainer's approval (`crates/reference/` is protected).

**What the references test.** They test the combinations that the solver can select, so
`m2-combinations` depends on `m2-reference-rows`. The kernel tasks `m2-math`, `m2-euler` and
`m2-hllc`, and the boundary task `m2-boundaries`, are units with their own tests, and run beside
the references, as M0b's and M1's did.

## Order

```
m1-reference-rows, reference-exact-public, rustdoc-gate ── m2-reference-contract
m2-reference-contract ── m2-reference-riemann ── m2-reference-smooth ── m2-reference-rows
convergence-view, rustdoc-gate ── m2-math
m2-math, m1-burgers ── m2-euler ── m2-hllc
outputs-cast, rustdoc-gate ── m2-boundaries
m2-reference-rows, m2-hllc, m2-boundaries ── m2-combinations ── m2-example
```

No M1 task waits for an M2 task, and no other plan's `tasks.json` changes. Each edge to another
plan holds the rule that two tasks that may run at once own disjoint paths:

- **After `rustdoc-gate`.** It owns all of `crates`, so every M2 task is ordered after it. The
  alternative, `rustdoc-gate` waiting for M2's references, would hold every open task behind it
  in the strict-rust, guardrails and tracking-view plans (the M1 plan, Order) for four reviews
  by the code owner.
- **The references after M1's and `reference-exact-public`.** `m2-reference-contract` shares
  `reference`'s files with `m1-reference-rows`, the last of M1's references, and
  `crates/reference/src/advection.rs` with the viewer's `reference-exact-public`.
- **`m2-math` after `convergence-view`** (viewer plan), which adds a logarithm to
  `crates/kernels/src/math.rs`. The kernel line's three tasks are shorter than the references'
  four, so the wait costs M2 nothing unless the viewer slips. If it does, a plan PR may swap the
  edge, `convergence-view` after `m2-math`: they share only that file's list of wrappers.
- **`m2-euler` after `m1-burgers`,** which owns `crates/kernels/src/lib.rs` and
  `crates/kernels/src/burgers.rs`, and through it after `m1-signed-speeds`, which owns
  `system.rs` and `advection.rs`.
- **The solver's tasks after `outputs-cast`** (outputs plan): `outputs-checkpoint` and
  `outputs-cast` own all of `crates/solver/src`, and `outputs-checkpoint` also all of
  `crates/solver/tests` and `xtask/src/determinism.rs`. M2's example then writes the named
  outputs, and `mesh.boundary`, which `outputs-checkpoint` adds, exists for `m2-boundaries` to
  extend.
- **Three lines run in parallel:** the references, in series because they share `reference`'s
  files and each builds on the one before; the kernels; and the boundaries.

## Tasks

Acceptance tests are named `<crate>::<module or test file>::<test>`.

| Task | Protected paths | `changes-results` |
|---|---|---|
| `m2-reference-contract` | `crates/reference/` | no |
| `m2-reference-riemann` | `crates/reference/` | no |
| `m2-reference-smooth` | `crates/reference/` | no |
| `m2-reference-rows` | `crates/reference/` | no |
| `m2-math` | none | no: new functions only |
| `m2-euler` | none | no: advection and Burgers gain a trait, no flux changes |
| `m2-hllc` | none | no |
| `m2-boundaries` | none | no: periodic runs keep their bits, which the hash checks |
| `m2-combinations` | none | no: new combinations, no existing output changes |
| `m2-example` | none | no: new hash lines only (ADR-20261217-1026) |

### m2-reference-contract

Euler's contract in `reference`, and the generic checks on it (The references, Checks).

- **The contract** (ADR-0042, point 1: one per system): an Euler problem is an axis, a Courant
  number, γ, the boundaries, and the initial averages of the five conserved variables in the
  global frame. A scheme is set up from it and advances one step at a time toward a time it is
  given, as M1's stepped contract does, and reports its averages, its cells along each axis,
  its steps, its time and the bound its last step used. Reuse the shared checks over M1's
  `Contract` wherever they apply; a check that applies to more than one system is not written
  twice.
- **The checks** of the list in "Checks", and the refusal of `tvd` or `monotone` for a system
  with more than one variable.
- **`Boundary` gains `Outflow`.** The contract fills the ghost cells of an outflow face as
  Numerics says, so that the checks can run outflow problems; the outflow check itself comes
  with `m2-reference-riemann`. Test: the ghost cells of each outflow face copy the interior cell
  next to it, every variable.
- **Margins.** Derive the conservation margins for the Euler fluxes (LLF, HLLE and HLLC with the
  fan bounds of Numerics) and the PLM stages, and the margins of the bound and the step rule
  with `reference`'s square root.
- **Controls.** In `reference`'s tests, written independently of `kernels`: donor cell with
  Rusanov's flux at the speed max(|u_L| + c_L, |u_R| + c_R) and forward Euler, which passes
  every generic check of its properties. Each bad scheme fails the check it targets:
  - a mirror that reflects without negating the normal velocity fails the mirror check;
  - a scheme that takes the x velocity as the normal one along every axis fails rotation;
  - a bound that leaves out the sound speed fails the wave-speed bound;
  - a step longer than ν Δx / max(|ū| + c) fails the step rule;
  - an update of the primitive variables instead of the conserved ones fails conservation;
  - a scheme that drives a pressure negative fails admissibility.
- **Existing tests** whose literals or signatures change are edited openly. The PR asks the code
  owner for `changes-tests` (ADR-0033, point 7) only if `cargo xtask test-integrity` reports
  one of those edits.

### m2-reference-riemann

`reference::euler`: the exact Riemann solver, the exact cell averages of the Riemann problems,
and the checks against them (The references).

- **The exact solver,** arithmetic only, as "The exact Riemann solver" says. Self-tests: p* and
  u* of tests 1–4 round to Toro's Table 4.3, and test 5's chain holds (the anchor, both exact
  comparisons of rounded digits); Newton's method converges within its limit on every problem,
  and fails its assertion when given too few iterations; so do the roots.
- **Exact averages,** with their rounding bound in `thresholds.rs`, derived as
  `EXACT_AVERAGE_ROUNDING` is. Self-tests: the averages conserve each total while no wave has
  reached a boundary; over a fan they match a fine quadrature of the sampled solution.
- **The checks:** moved correctly, the shock position, and outflow (Checks). Moved correctly is
  also public on averages, given one of the Riemann problems' runs and the averages at its end
  time, so that `m2-example`'s tests can apply it to the example's output, as
  `m1-reference-exact` makes its checks public. A run is one that the checks themselves make,
  since their thresholds are derived for those runs. Test: the public check passes a control's
  averages and fails the initial data.
- **Positive controls,** written in `reference` independently of `kernels`: donor cell under
  forward Euler with LLF, HLLE and HLLC over the bounds of Numerics, and with Godunov's flux
  from the exact solver. Each passes every check its properties select, on every problem.
  **If a control leaves the admissible set** on one of Toro's tests (2, 3 and 5 are the
  candidates), the session stops and reports it: that is open question 3's trigger, and the plan
  then adds a positivity mechanism before `m2-combinations`.
- **Negative controls:** a no-op fails every moved-correctly check; a non-conservative update
  fails the shock position; reflecting ghost cells at either face alone fail the outflow check
  on the run whose shock leaves through that face, and periodic ones at either face alone fail
  it on both runs (Checks).
  - **A control that converts with γ = 5/3** for the problem's 7/5 fails the shock position on
    Sod, from the momentum: the Rusanov control of `m2-reference-contract`, which takes no power
    of the pressure, with that one constant changed. It reads the same conserved data as a 5/3
    gas at 5/3 times the pressure, and its flux is that gas's, so it converges to that gas's
    solution however fine the grid. Sod's shock then moves at 2.38 for 1.75 and has left the
    domain by t = ¼. Any window round the true shock at 0.94 then holds only its post-shock
    plateau, whose momentum is 0.2496, and, if its left edge lies left of its contact at 0.77,
    its left star state, whose momentum is about 0.52. Both exceed the true post-shock 0.2463,
    so the window's momentum puts the shock past the window's right edge, whatever the window.
    The density alone need not fail it: the plateau's 0.230 lies between the true states' 0.266
    and 0.125, so some windows give the true position. Its distance from the true averages
    tends to about 0.38 of the initial data's, so it is no control for moved correctly either,
    whose control is the no-op.
  - **A wrong sound speed is no control,** such as √(p/ρ): in LLF, HLLE and HLLC it sets only
    the bounds, so it changes only the dissipation, and a conservative, consistent scheme still
    converges to the right solution.

### m2-reference-smooth

The smooth waves: their exact averages, and the order and error-ceiling checks on them (The
references).

- **Exact averages** of the entropy wave and the shear wave (closed form, M0's profile
  translated) and of the simple wave (characteristics). Self-tests: the simple wave's feet
  converge within their iteration limit, and fail its assertion with too few iterations; its
  averages match a fine quadrature of the characteristic solution and conserve each total.
- **Positive controls:** the donor-cell controls of `m2-reference-riemann`, and PLM with each
  limiter and each of LLF, HLLE and HLLC under SSP-RK2 and SSP-RK3, the Euler versions of
  `checks::plm`, which reuse its slope and stage code on the primitive variables. Each passes
  every check its properties select.
- **The ceilings:** the derived order-1 ceilings on the entropy wave, one per flux, each 1.5
  times its derived error as M0's is; the measured order-2 ceilings, one per PLM row on each of
  the three smooth waves, with their re-measure test (ADR-20261215-2128, rule 4) and, where the
  session derives it, Fromm's anchor (rule 3). The error ceiling is also public on averages,
  given an Euler row, one of the entropy wave's runs and the averages at its end time, for
  `m2-example`'s tests. Test: it passes a control's averages and fails those of a wrong
  amplitude.
- **Negative controls:** twice the dissipation fails each order-1 ceiling, as M0's
  `ERROR_CEILING_FACTOR` below 2 ensures. A PLM control that converts with γ = 5/3 fails the
  simple wave's order-2 ceilings: on the same conserved data its sound speed is
  (5/3)/√(7/5) ≈ 1.41 times the true one, so its acoustic waves move at the wrong speed and its
  error tends to a constant as N grows, while the ceilings shrink with N. A wrong sound speed
  alone, such as √(p/ρ), is no control here either.

### m2-reference-rows

The 21 Euler rows of `reference::combinations::TABLE`, each with a doc comment that derives its
claims. The rule is M1's decision 1, applied to Euler:

- donor cell with forward Euler and each of LLF, HLLE and HLLC, 3 rows: formal order 1;
- PLM with each limiter and each of LLF, HLLE and HLLC under SSP-RK2 or SSP-RK3, 18 rows: formal
  order 2;
- every row: neither `tvd` nor `monotone`, the boundaries `periodic` and `outflow`, and the
  Courant limit its derivation gives on the linearised system (Numerics), which
  `m2-combinations` copies into `COURANT_MAX`. If a limit falls below the reference runs'
  ν = 0.45, the Euler runs get a Courant number of their own in `thresholds.rs`, and the
  ceilings are derived and measured again at it, as M1's `m1-reference-rows` says.

The rows fix the names the solver uses: `Euler` for the system and `HLLC` for the new solver;
the rest are M0b's. `every_m2_component_has_a_row` checks the Euler rows as
`every_m1_component_has_a_row` checks Burgers': 21 rows, 6 uses of each limiter, 7 of each
Riemann solver and 9 of each SSP integrator, each combination once, donor cell exactly with
forward Euler, and HLLC with Euler only. The seven tests
`every_euler_row_of_*_holds_on_its_control`, one per method, run, for each Euler row, the positive
control with that row's scheme against every check that the row's properties select, and
`every_euler_row_holds_on_its_control` checks that every Euler row is of exactly one of their
methods. `every_euler_row_lists_both_boundaries_and_neither_tvd_nor_monotone` checks
the third rule on every row, and `the_euler_courant_limits_match_their_derivations` checks each
row's Courant limit against its derivation's arithmetic, as `thresholds.rs`'s tests check its
constants. Existing tests that count the whole table come to count their own system's rows, as
M1's did; the PR asks for `changes-tests` only if `cargo xtask test-integrity` reports the
edits.

### m2-math

`kernels::math` gains what M2's kernels and example call:

- `pow`, over `libm::pow`, for the fan bounds (#1223 has since moved them to `log`, `log1p` and
  `expm1`): its domain asserted on every call (a positive, finite base and a finite exponent),
  as `sqrt`'s is;
- `cos`, over `libm::cos`, for the exact cell averages of Shu–Osher's sine in `m2-example`.

Nothing else in `kernels::math` changes: M4 decides the checks and the backends (open question 1).

Tests compare bits: exact cases of `pow` and `cos`, and `pow` refusing a negative base.

### m2-euler

`kernels::euler` (new): the Euler equations as an `EquationSystem` with `WaveSpeedBounds`, and the
admissibility trait (Numerics), in `kernels::system`, with its implementations for advection
(`advection.rs`) and Burgers (`burgers.rs`). Tests compare bits:

- the conversions round-trip on dyadic states, and |v|² gives the same bits for every
  permutation of the velocity;
- the flux along every normal matches hand-computed values on a state with distinct velocity
  components;
- the signal range is [u − c, u + c], and the fan bounds hold the wave speeds of Toro's five
  tests, computed from his published star states, and both states' ranges;
- the fan bounds are mirror symmetric bitwise;
- a non-positive density or pressure is not admissible; for advection and Burgers every finite
  state is;
- Euler's parameters refuse a γ outside (1, 5/3], at either end (Numerics, The equation of
  state);
- LLF and HLLE on Sod's states match hand-computed values.

### m2-hllc

`kernels::euler::hllc` (new): HLLC as a `RiemannSolver<Euler>`, per system (ADR-0037, point 2),
with the checks of Numerics in its flag. Tests compare bits:

- the flux takes each of the four cases;
- on a stationary contact with a shear, the flux is (0, p, 0, 0, 0) bitwise, up to the signs of
  the zeros, on data whose star states equal its face states bitwise, such as densities that
  are powers of two (S* is ±0 on every stationary contact); a moving contact is not tested
  bitwise (Numerics);
- it is consistent, F(U, U) = f(U), and mirror symmetric bitwise, S* = 0 included;
- the flag is false for a contact speed outside the fan, and for a face state that is not
  admissible.

### m2-boundaries

Outflow, and the dispatch of boundaries per face (Numerics):

- `mesh::ghost`: an outflow fill, beside `PeriodicFill`, which copies the interior cell next to
  a face into each of its ghost cells, along each active axis in the order periodic fills them;
- `solver::time_loop`: a boundary per face of the block, set at init from `mesh.boundary`, and
  the ghost fill of each stage dispatched per face with a `match`;
- `solver::problem`: each combination's boundaries, copied from its row, and init's refusal of
  a boundary they do not list. Advection's and Burgers' combinations list `periodic` only.

Tests: the outflow fill writes every ghost cell from its face's interior cell; an unknown
boundary is refused with the allowed values; and a boundary outside the combination's row is
refused, naming it. Periodic runs keep their bits: the determinism hash's existing lines must not
change.

**A step fills each face's ghost cells by its boundary** (`crates/solver/tests/boundaries.rs`).
No combination in `COMBINATIONS` lists `outflow` before `m2-combinations`, so the test defines
its own, whose boundaries list both, as `crates/solver/tests/restart.rs` defines
`ScaledDonorCellLlf` over its test system `Scaled`: donor cell, LLF and forward Euler over
advection, one stage per step. LLF on advection is upwind up to round-off
(`crates/kernels/src/riemann.rs`): a ghost cell upwind of the domain changes the update next to
it by ν times the jump across that face, while one downwind changes its update by an ulp or not
at all. So the test
runs at a speed of each sign, and at each compares only the cell next to the upwind face:

- at a = +1 the low face's ghost cells feed the first cell's update: that run pins the low face;
- at a = −1 the high face's feed the last cell's: that run pins the high face.

At each sign it takes one step under `outflow` and one under `periodic`, from data whose two end
cells differ, and compares the cell next to the upwind face with hand-computed values, bitwise:
under `outflow` it updates as with ghost cells that copy it, under `periodic` as with ghost
cells that wrap. A time loop that still calls the periodic fill, or a `match` with a wrong arm
for either face, fails one of the four. In M2 one key sets every face (Numerics, Outflow), so
the two boundaries run in turn, not on one block.

Four existing test files change with it. `commands.rs` expects the message that refuses
`outflow`, which changes; `restart.rs` defines a combination, which must now declare its
boundaries; and in `advection_reference.rs` and `burgers_reference.rs` a comment says that the
solver has no boundary condition but the periodic one, which becomes false.

### m2-combinations

- `solver::problem`: `Variables for Euler`, and one named type per Euler row of
  `m2-reference-rows`, each in `COMBINATIONS` with its row's `COURANT_MAX` and boundaries.
- `solver::problem`: the admissibility trait in the bound of the combination's system, so
  `Scaled` in `crates/solver/tests/restart.rs` implements it; `solver::time_loop`: its per-row
  flag in the conversion loop, and the backstop's refusal (Numerics, Admissible states).
- `crates/solver/tests/euler_reference.rs` (new): the Euler contract over the solver, and a test
  that runs every Euler combination against its row, outflow included. The listing test that
  `m1-combinations` writes comes to see three files: every entry is run by exactly one of them.
  That edits an existing test, so the PR asks for `changes-tests` only if
  `cargo xtask test-integrity` reports the edit.
- `crates/solver/tests/no_alloc_after_init.rs`: every Euler combination steps without
  allocating after init.
- A test that a state with a negative pressure, set at the start of a step, is refused with a
  `StepError` that names its block, cell and variable. That is the backstop's.
- **A test of the per-row flag**, in `crates/solver/src/time_loop.rs`, as its tests show that a
  false Riemann flag stops the run at the row's assertion (ADR-20261215-1518, Enforcement). As
  `FlagsLargeStates` stands in there for a wrong bound, a test-local system stands in for an
  inadmissible state: it calls a state above a set value not admissible, and its conversion,
  written in the test, has no per-cell check (tidy allows `debug_assert!` only in `kernels`), so
  the row's assertion is reached in the builds that tests run in. Its first SSP-RK2 stage takes
  one cell above that value, from a state that the backstop accepts, and the next stage stops at
  the conversion loop's assertion of that row, with a message that names the sweep and the row.
  A loop without that assertion does not stop, and fails the test.
- The PR reports the Euler suite's time in CI. If it binds, the lever is ADR-0042's split gate
  (point 6), not fewer combinations (the M1 plan, decision 1).

### m2-example

- `crates/solver/examples/euler.rs` (new): the example problem `euler`, whose problem lives in
  the library, in `solver::euler` (new), as `m1-example`'s does, so that the tests run it
  through `solver::cli::execute`. Its keys choose a shock tube (ρ, u, v, w and p on each side
  and x₀), the entropy or the shear wave of The references (its amplitudes of ρ, v and w; v
  and w are zero in the entropy wave), or Shu–Osher (no keys of its own); `euler.gamma`,
  `mesh.boundary` and the `scheme.*` keys choose the rest. No defaults: every key is spelt out.
- **Shu–Osher** (Shu and Osher 1989), rescaled from [−5, 5] to [0, 1], which leaves the Euler
  equations unchanged: ρ, u, p = 3.857143, 2.629369, 10.33333 for x < 0.1, and
  1 + 0.2 sin(50x − 25), 0, 1 after it, with outflow boundaries, to t = 0.18. Those are the
  values usually quoted, which the session checks against the paper. Its initial averages take
  the sine's exact average over each cell, through `math::cos`. In M2 it has no accuracy check
  (open question 5).
- **Its tests,** in `crates/solver/tests/euler_example.rs` (new), drive `solver::euler` through
  `solver::cli::execute`:
  - a configuration that lacks one of its keys, each in turn, or that adds an unknown one, is
    refused with a configuration error that names the key, and writes nothing, as is a γ
    outside (1, 5/3], with the range in the message;
  - two configurations that differ only in their `scheme.*` keys run the two combinations
    they name, as the outputs record;
  - Sod's configuration, which is one of `reference`'s runs, moves correctly: its last output
    passes the public moved-correctly check, and its initial data fails it;
  - the entropy wave's configuration, one of `reference`'s runs, passes its row's public error
    ceiling, and a wrong amplitude fails it;
  - Shu–Osher runs to its end time with every output admissible.
- **The determinism hash:** canonical problems of the example `euler` that cover each new
  component: Sod with PLM, MC, HLLC and SSP-RK2; Toro's test 2 with donor cell, HLLE and forward
  Euler, which reaches near vacuum; Shu–Osher with PLM, MC, HLLC and SSP-RK3; and the shear
  wave with PLM, van Leer, LLF and SSP-RK2, which is periodic. The new lines go in
  `crates/solver/determinism.txt`, and the existing ones must not change, so `RESULTS_VERSION`
  stays (ADR-20261217-0324). `the_canonical_set_covers_every_m2_component` checks that the
  set names the Euler system, HLLC and outflow.
  The task also adds `"euler"` to the `examples` of `//:determinism` in the root `BUILD.bazel`,
  which name the binaries that the test gets: without it, the test fails on the first of these
  problems.

## Open questions for the code owner

All six are decided, each as this plan recommended (recorded on 2026-12-23):
<https://github.com/namicfd/nami/pull/1012#issuecomment-7977498911>. Each question keeps its
options and their reasons, and ends with the option that holds.

1. **`sqrt` and the speed target.** `docs/ARCHITECTURE.md` § 4(a) and ADR-0043 asked for a
   decision before M2: the layout prototype measured nami at 1.9× Athena++ with `f64::sqrt`
   behind `debug_assert!`s, and at 0.1× to 0.9× with a copy of today's `math::sqrt` (libm's
   inline-asm `sqrtsd` and an `assert!` per call), depending on inlining. A loop vectorises
   only if no call in it can panic and LLVM can vectorise every function it calls (the
   prototype's findings 1 and 2). M2's Euler face loops call `math::sqrt` four times (since
   #1223, up to eight in the bounds on the fan), the new `math::pow` three times (since #1223:
   `log`, `log1p` and `expm1`, four calls), and `math::min` and `math::max`, and each of them
   asserts on every call (`crates/kernels/src/math.rs`). libm's `sqrt` is opaque inline asm, and
   its `pow` a software routine with branches, whose cost the prototype did not measure. So no
   change to `sqrt` alone makes M2's loops vectorise.
   - (a) **Decide at M4, and change nothing in M2.** `m2-math` adds `pow` and `cos`, asserting
     on every call as `sqrt` does, and M2's kernels call `math::sqrt`, `pow`, `min` and `max`
     as they are: their face loops stay scalar. M4's plan, which brings the first comparison
     with Athena++ (`docs/ARCHITECTURE.md` § 2), decides the checks and the backends of the
     four together, measured on nami's own 3D kernels, and whether the fan bounds keep their
     powers. M2's kernels fold their per-face checks into row flags anyway (Rules that bite),
     and those flags are what would cover per-call `debug_assert!`s, so the change M4 picks
     needs no new checks in them. Pro: no work and no policy change on a 1D milestone that
     measures no speed. Con: M2's Euler kernels run scalar until M4, and ADR-0043's "before
     M2" is met by a ruling that defers the decision.
   - (b) **Hot-loop entry points now** for `sqrt`, `pow`, `min` and `max`, their domain checks
     `debug_assert!`s that the row flags cover in every build (ADR-20261215-1518, point 1), as
     configuration C's per-block backstop covered `sqrt` in the prototype. The backends stay
     libm's. Pro: the face loops lose their panic exits, so M4 changes only backends. Con:
     four functions beside today's four that buy no speed in M2, since libm's `sqrt` and `pow`
     still keep the loops scalar.
   - (c) **Decide the backends now too,** with (b)'s entry points, in a policy ADR in
     `m2-math`: for `sqrt` one of `std` for `kernels` (`f64::sqrt`, which weakens ADR-0003's
     compiler-checked no-allocation), a small audited `unsafe` wrapper over the hardware
     instruction (amends ADR-0014 and § 5.1's "never rewritten with intrinsics"), or a patched
     libm with VEX encoding (amends ADR-0001, and still does not vectorise), and a decision on
     `pow`. `core::f64::math::sqrt` is still unstable on 1.100. Pro: the speed question is
     settled early. Con: a policy change chosen without a 3D kernel to measure it on.

   Decided: (a), as recommended.

2. **The equation of state's interface.** ADR-0037, point 2, leaves it to M2's plan, and ADR-0035
   lists adiabatic and isothermal gas as core physics.
   - (a) **No separate trait in M2.** The γ-law lives in Euler's parameters. Isothermal gas has
     no energy equation, so it is another set of conserved variables, a system of its own that
     reuses LLF and HLLE, in the plan that first needs it (isothermal MHD or a later
     hydrodynamics plan, neither of them planned yet). A trait for the equation of state comes
     with the second adiabatic one, designed from two examples. Pro: the least code; no
     interface guessed from one example (`docs/ARCHITECTURE.md` § 2). Con: Euler and MHD each
     write the γ-law, until the trait comes.
   - (b) **An `EquationOfState` trait now,** with pressure from density and internal energy, its
     inverse and the sound speed, implemented by `IdealGas` only, and `Euler<Eos>` generic over
     it. The fan bounds and the exact solver stay γ-law only. Pro: MHD reuses it. Con: one
     implementation, and a type parameter on every Euler type.
   - (c) **(b), and isothermal Euler in M2,** as a second system. Pro: two examples for the
     interface, and ADR-0035's core physics. Con: a fifth reference line (its exact solver and
     anchor), for a system M2's row does not name.

   Decided: (a), as recommended.

3. **Positivity mechanisms.** ADR-0036, point 2, and `docs/ARCHITECTURE.md` § 3.2 name first-order
   flux correction, the Zhang–Shu limiter and counted floors. The guardrails plan's
   `floor-activation-count` and the M0 plan expected the first of them in M2, though M2's row
   names none.
   - (a) **None in M2.** Every state is asserted admissible, and a run that leaves the set stops
     with a message that names the cell. No row claims positivity preservation. If a
     `reference` control leaves the admissible set on one of M2's problems, the reference
     session reports it and the plan adds first-order flux correction before
     `m2-combinations`. Pro: no machinery for a failure that has not happened; PLM on primitive
     variables keeps its face states admissible, and Toro's book shows second-order schemes on
     his tests with no positivity fix (from memory: his Chapter 14). Con:
     `floor-activation-count` keeps waiting for the first scheme with a mechanism.
   - (b) **First-order flux correction in M2,** as phase 6 of the step (ADR-0038): a face whose
     high-order update would leave the admissible set falls back to the first-order flux,
     counted per step in the scalars output, with `floor-activation-count`'s test as its check.
     Pro: robust on strong shocks; the guardrail gets its target. Con: two more tasks, a reference
     check for the counts, and a dependency on the outputs plan's scalars.
   - (c) **Claims, no mechanism:** donor cell with LLF or HLLE over guaranteed bounds keeps
     states admissible for ν ≤ ½ (Guermond and Popov 2016; Einfeldt et al. 1991), so those rows
     declare positivity preservation and a reference check runs them on a near-vacuum problem.
     Pro: exercises ADR-0042's positivity property cheaply. Con: one more reference check, for a
     claim that only first-order rows make.

   Decided: (a), as recommended.

4. **The smooth waves.** ADR-0007's convergence tier needs smooth problems with exact solutions.
   - (a) **The entropy and shear waves only:** exact averages in closed form, derived order-1
     ceilings on the entropy wave, measured order-2 ones on both. Pro: the cheapest. Con: they
     run only the contact and shear fields; a wrong constant in the acoustic waves, such as an
     HLLC star state, is caught only by the Riemann problems' derived ratios.
   - (b) **(a) and the isentropic simple wave,** whose exact averages come from the
     characteristics, with M1's bisection: the observed order for every row and measured
     order-2 ceilings on the acoustic field. Pro: anchors the acoustic waves' accuracy, with
     code M1's reference already has. Con: more reference code and CI time; no order-1 ceiling
     on it.
   - (c) **(a) and a small-amplitude sound wave** against linear theory, as Athena++'s
     linear-wave test does. Pro: simple to set up. Con: its exact solution is exact only to
     O(ε²), which must stay below the errors at N = 256.

   Decided: (b), as recommended.

5. **Shu–Osher's anchor.** It has no exact solution. ADR-0007 asks for reference data from
   `PyClaw`, committed with provenance, and ADR-20261215-2128 measures order-2 ceilings of
   smooth problems only.
   - (a) **`PyClaw` data in M2:** a pinned `PyClaw` run under `uv` in `tools/`, its output and
     provenance committed, an L1 ceiling with a policy ADR that extends ADR-20261215-2128 to
     benchmark problems. Pro: ADR-0007's tier, complete. Con: the Python toolchain, a protected
     `tools/` task and a policy ADR, in a milestone about the system.
   - (b) **`reference`'s own fine-grid run** as the data. Con: not anchored outside the swarm,
     and `reference` cannot evaluate the sine.
   - (c) **In M2, Shu–Osher runs in the example and the determinism hash,** with admissible states
     checked, and no accuracy check. Its data and norms come with the plan that builds ADR-0042,
     point 5's benchmark regressions. Pro: M2's row runs, and every component it uses is
     anchored by the other problems. Con: a bug that only the shock's interaction with the
     entropy waves shows goes unanchored until then.

   Decided: (c), as recommended.

6. **Thresholds on the Riemann problems.** ADR-0007's table gives Sod and Toro's tests an L1
   error ceiling and rate bounds. No derivation of a captured shock's L1 error is known, as M1's
   decision 5 found for Burgers.
   - (a) **Derived checks only,** as M1's decision 5: moved correctly and outflow by separation,
     and the shock position against Rankine–Hugoniot. Pro: no new policy; wrong physics (a wrong
     wave speed, a wrong star state) still fails. Con: a bug that only adds dissipation at
     discontinuities passes while it stays under the separation ratios.
   - (b) **A measured L1 ceiling per row on each Riemann problem,** 1.5 times `reference`'s
     control's error, through a policy ADR in `m2-reference-riemann` that extends
     ADR-20261215-2128 to discontinuous problems; its owner paths then gain the ADR. Pro:
     ADR-0007's tier as written. Con: a policy change, and 21 rows times seven problems of
     pinned ceilings.

   Decided: (a), as recommended.
