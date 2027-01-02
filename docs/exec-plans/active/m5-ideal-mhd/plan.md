# Plan M5, part 1: ideal MHD in 1D, 2D and 3D, with constrained transport

## Goal

M5's row in `docs/ARCHITECTURE.md` § 2 reads "HLLD, ∇·B = 0, Brio–Wu, linear waves, Orszag–Tang,
field-loop advection", for ideal MHD from 1D to 3D. As with M4, that is too much for one plan, so M5
has two parts.

**Part 1, this plan, makes it correct:**

- ideal MHD with the γ-law, first in 1D, then along two and three axes;
- LLF and HLLE on it, and HLLD;
- the magnetic field on the faces, moved by constrained transport (CT), on many blocks and threads,
  with the same bits for any number of them;
- outputs, checkpoints and restart of the face field;
- the references for all of it, before the features they test.

1D and CT are one plan because the layout, the contract in `reference` and the rows must fit both.

**Part 2** gets its own plan, once `m5-ct-one-block` is on `main`. "Part 2", below, lists what it
holds: VL2, the benchmarks that need stored data, positivity and speed.

**Out of scope of both parts:** isothermal gas, passive scalars, Roe's solver, PPM and
characteristic reconstruction, diffusion and resistivity, curvilinear coordinates (M6), more than
one process (M7), refinement (M8), and new boundary types.

"Open questions", at the end, holds five questions to the code owner. **None is decided.** The plan
is written as if each recommendation held, and each question names the tasks that change if not.

## What waits for M4

M4 has six open tasks. On 2026-12-31 they are `m4-team`, `m4-multi-axis`, `m4-blocks`,
`m4-threads`, `m4-shallow-combinations` and `m4-example`.

| M5 task | Waits for | Why |
|---|---|---|
| `m5-mhd-system`, `m5-hlld`, `m5-corner-field` | nothing in M4 | they touch only `kernels` and ADRs |
| `m5-face-ghosts` | nothing in M4 | it touches only `mesh::ghost`, which M4 has finished |
| `m5-reference-exact` | nothing in M4 | new files in `reference` |
| `m5-reference-contract` and the references after it | `m4-shallow-combinations` | a new `System` changes `combinations.rs` and the tests of `multi_axis` |
| `m5-mhd-1d` and all solver tasks after it | `m4-example` | they share the solver's files and hashes |

## Numerics

"Prototype" marks a number measured with a throwaway Rust program of the scheme described here,
which is not in the repository. Those numbers show that the checks are feasible. They are no
thresholds: each task derives or measures its own.

Papers are cited in short: **GS05** and **GS08** are Gardiner & Stone 2005 and 2008, **BKW** is
Bouchut, Klingenberg & Waagan 2010, **RJ** is Ryu & Jones 1995, and **MK** is Miyoshi & Kusano 2005.
"Sources" gives them in full, and says what the planner could not read.

### The equations and the state

In units without 4π, with p* = p + ½|B|² and E = p/(γ−1) + ½ρ|v|² + ½|B|²:

- ∂ρ/∂t + ∇·(ρv) = 0
- ∂(ρv)/∂t + ∇·(ρvv − BB + p*I) = 0
- ∂E/∂t + ∇·((E + p*)v − B(v·B)) = 0
- ∂B/∂t − ∇×(v×B) = 0, with ∇·B = 0

**Eight variables per cell:** ρ, the momentum, E and the three components of B, in the global frame.
|v|² and |B|² add their squares smallest first, as Euler's |v|² does, so that no permutation of the
axes changes a conversion. γ is held to (1, 5/3], as Euler's.

**Where B lives** depends on the number of active axes:

- **One active axis.** All of B is in the cells, and M4's scheme runs unchanged. The component along
  the axis is constant in time and has zero flux. Init refuses initial data in which it varies.
- **Two or three active axes.** For each active axis a, the average of B_a over each face normal to
  a is the primary value. The cell's B_a is the mean of its two faces (GS05, Eqs. 19–20), set after
  every stage. The energy is not corrected for it. A component along an inactive axis stays in the
  cells and is updated by its fluxes, like the density.

So with three active axes the cells' B is wholly derived, and with two, one component is not.

### Riemann solvers

- **The normal field** at a face is one number for both sides: the face's own value, or the constant
  in 1D. It is not reconstructed. A small trait that MHD alone implements writes it into both states
  (ADR-20261225-0807, point 10). Its flux is zero.
- **LLF and HLLE** are the generic ones of `kernels::riemann`, over the bounds below.
- **HLLD** (MK) has five waves: two fast, two Alfvén and the contact. It is exact for an isolated
  contact and for an isolated rotational discontinuity, which `m5-hlld` tests. Where the formula of
  a star state is 0/0, at a switch-on wave, the state keeps its transverse velocity and field. MK
  give the test for that, from memory (Sources). The code computes it without a silent floor.
- **Equal states give the physical flux bit for bit.** A wrapper type, `ExactAtRest<R>`, returns the
  physical flux where the two states are bitwise equal, and R's flux elsewhere. It is a select, not
  an early return, and serves MHD's HLLE and HLLD. LLF has the property already. So the other
  systems keep their bits. "What stays bitwise, and why" says why it is needed.

### Bounds on the wave speeds

ADR-0036, point 2, and ADR-20261225-0807, point 3, ask each system for speeds that are proven to
hold every wave of the Riemann fan. **The planner found no such proof for MHD.** Question 1 puts
that to the code owner. The plan proposes the speeds of BKW, Proposition 3.2. They hold for one
value of B_x on both sides, which CT gives.

With α = (γ+1)/2, π = p + ½|B_⊥|² − ½B_x², c_f the fast speed of a state, and (·)₊ the positive
part, the left speed is S_L = u_l − D_l, where

```
X_l = [ (u_l − u_r)₊ + (π_r − π_l)₊ / (ρ_l c_f,l + ρ_r c_f,r) ] / c_f,l
x_l = 1 − X_l / (1 + α X_l)
D_l = (the fast speed of the left state with |B|²/ρ replaced by |B|²/(ρ x_l)) + α c_f,l X_l
```

and the right speed is the mirror image, with (π_l − π_r)₊. Between equal states D is the fast
speed. The formula needs only arithmetic and square roots.

- **What is proven** (BKW): with these speeds HLL keeps density and pressure positive and satisfies
  the discrete entropy inequalities, under a CFL condition on the speeds.
- **Then they are widened** to hold u ± c_f of both states, since LLF and HLLE check that. Widening
  keeps both properties, because the wider average is a convex combination of the narrower one and
  the two states. So does LLF's symmetric fan. This step is the planner's argument, not BKW's.
- **What is not proven:** that they hold every wave of the exact fan; anything for HLLD; and
  positivity of nami's runs, whose step uses the cells' speeds, and may have several active axes.
- **Rounding.** The speeds are plain `f64` results. Euler steps each operation outward because its
  claim is a bound. Here there is no such claim to protect.

Prototype, against exact solutions: the speeds held the shock in all of 16 000 single fast shocks
and all of 16 000 symmetric collisions. At B = 0, over 80 000 random states with ρ in 10^±2, p in
10^±3 and |Δu| up to 3 times the left sound speed, the exact fan of Euler was not held in about 11 %
of the cases, and in about 18 % by the usual estimate, min(u) − max(c_f) and max(u) + max(c_f). The
shares depend on how the states are drawn. Neither is a bound on the exact fan.

### The edge electric field

For an edge along c, let (a, b, c) be cyclic: (x, y, z), (y, z, x) or (z, x, y). The field there is
E_c = v_b B_a − v_a B_b. Four faces meet at the edge. The fluxes on them already hold E_c:

- a0, a1: −F_a[B_b] on the two faces normal to a, below and above the edge along b;
- b0, b1: F_b[B_a] on the two faces normal to b, below and above it along a;
- the four cells around it give v_b B_a − v_a B_b from their primitive variables.

**The scheme is GS05's E^c** (their Eq. 42, with Eqs. 46 and 51), which ADR-0036 names as
Gardiner–Stone upwind CT. Each face adds a derivative, taken from the side that its mass flux comes
from, and the mean of both sides where the mass flux is zero. In that notation, let

- as0, as1: a0 or a1, picked by the mass flux on the face of b0, and of b1;
- bs0, bs1: b0 or b1, picked by the mass flux on the face of a0, and of a1;
- ct0, ct1 and cs0, cs1: the cell values that the same picks take.

```
pa = ¼ ((a0 + a1) + (as0 + as1))
pb = ¼ ((b0 + b1) + (bs0 + bs1))
pc = ¼ ((ct0 + ct1) + (cs0 + cs1))
E_c = pb                if pa = pc
E_c = pa + (pb − pc)    otherwise
```

In exact arithmetic this is GS05's formula. The order of the operations is this plan's, and is what
makes the bitwise tests hold. An arithmetic mean of the four faces is simpler, but GS05 show that it
does not reduce to the 1D scheme, and a prototype confirms it (Checks).

**The update of a face** follows from Stokes' theorem on it: for the face normal to a,

∂B_a/∂t = −(E_c(b+) − E_c(b−))/Δx_b + (E_b(c+) − E_b(c−))/Δx_c,

with the terms applied in the order x, y, z of the derivative, and a term along an inactive axis
left out. Each edge enters the four faces around it with opposite signs, so the divergence

(∇·B)_cell = Σ_a (B_a(a+) − B_a(a−))/Δx_a

does not change in exact arithmetic.

### Time integration, step and limit

- **The same table of stages** as every system: forward Euler, SSP-RK2 and SSP-RK3. The face field
  has the same registers as the cells, and goes through the same combination in the same order.
- **A stage:** fill the ghosts of cells and faces; compute the primitive variables; compute the
  fluxes along every active axis, over one more layer of cells in each transverse active direction;
  compute the edge fields, all from this stage's state; update cells and faces; set the cells' B
  from the new faces.
- **Time step.** M4's: the least over the active axes of νΔx_a/max(|v_a| + c_f,a), with c_f,a the
  fast speed along a from the cell's state.
- **Courant limit.** M4's rule: the row's limit in 1D over the number of active axes. M4's argument
  covers the cell-centred part, on the linearised equations. **It does not cover CT:** the edge
  fields couple the axes. The runs of the references are the evidence there. For the 3D scheme of
  GS08 with six Riemann solves, the authors found stability below ½ by experiment; it is another
  integrator, so that supports only the size of the number.
- **VL2 fits later.** The edge kernel takes the fluxes and the primitive variables of whatever state
  the caller hands it, so a corrector at the half step needs no other kernel.

### Storage

- **One pool per face component,** of one variable, with the block layout of the cells. The face
  below cell i along a sits in the slot of cell i. The upper face of the last cell sits in the first
  ghost slot, which every layout has. So ARCHITECTURE § 4(c)'s "one extra cell" needs no new layout.
- **Edge fields** use one pool per edge direction in the same way. A run with two active axes has
  one edge direction, and a run with three has three.
- **A 1D run allocates none of this.** Neither does any other system.

### Blocks and threads

- **What is exchanged.** The cells, as in M4. Of the face component a, only the layers across the
  axes other than a, in the order x, y, z, with M4's buffers between threads.
- **A face layer is one row longer.** `mesh::ghost` copies only the interior cells along the axes
  after the layer's own. The upper face of the last cell lies in a ghost slot, so its row would be
  left out, and the edge fields at the block's upper corners need it. So `m5-face-ghosts` gives the
  exchange and both fills a layer for faces, which takes the n + 1 faces of the block along a.
  Exchanging component a along a as well would not do: at an outflow boundary the fill would
  overwrite the upper face.
- **A face that two blocks share** is stored by both and updated by both, from the same inputs in
  the same order. So the two copies stay equal bit for bit, and are never exchanged. In builds with
  debug assertions the solver asserts it at every step for blocks of one thread. The decomposition
  test covers the rest.
- **Edge fields are not exchanged.** Each block computes those on its own surface from the extra
  layer of fluxes, whose inputs are ghost cells with their owner's bits.
- **NaN in the ghosts** (`ghost-nan-fill`) covers the face pools too, but for the upper face of the
  last cell, which is data. A slot of component a beyond that face is never filled, so in debug
  builds it stays NaN and shows if it is read.
- **An outflow boundary** copies the transverse layers from the nearest interior row. The face on
  the boundary itself is updated like any other.

### The initial field

A problem gives the averages of B over the faces. A helper takes them from the averages of a vector
potential over the edges, plus a uniform field, by differences. It computes each edge's value once,
so that its rounding cancels in the divergence, which is then round-off by construction. Init
refuses a field whose divergence is above a bound on that round-off: the largest |Σ_a ΔB_a/Δx_a| ·
min Δx may be at most K · ε · max|B|. `m5-ct-one-block` derives K by counting the operations. The
bound assumes that each difference of the potential is about as large as B itself. Init refuses a
field that comes from much larger ones that cancel.

### What stays bitwise, and why

- **Any number of blocks and threads** gives the same bits: every value of a face or edge has one
  formula with one order of inputs, wherever it is computed.
- **The other four systems keep their bits.** No generic kernel changes. The hash's lines show it.
- **The bitwise tests of ADR-0042, point 4, hold for CT** in the cases that M4 settled. ADR-0042 and
  `docs/ARCHITECTURE.md` § 7.4 left CT out until this plan showed how:
  - *Embedding.* Take data uniform along b. The two a-faces at an edge are equal, so a0 = a1 = as0 =
    as1 = pa. On the b-faces both states are equal, so with the exact flux b0 and b1 are the cells'
    values, and pb equals pc bit for bit, since the picks are the same. Then E_c = pa + 0 = a0,
    the 1D flux. Data uniform along a gives pa = pc and E_c = pb = b0 in the same way. That is why
    the formula has its two cases, and why equal states must give the physical flux exactly.
  - *Rotation.* The formula treats a and b differently only in the last line, and (x, y) → (y, z)
    keeps cyclic order and the order of the update.
  - *(z, x)* differs by round-off, as for every scheme since M4.

Prototype, for all of LLF, HLLE and HLLD with donor cell and forward Euler, van Leer and SSP-RK2,
and MC and SSP-RK3: a 1D wave along each axis in 2D and 3D boxes has every bit of the 1D run, signs
of zero included; so has the vortex in (y, z), and in 3D in (x, y) and (y, z). In (z, x) the largest
difference was 3·10⁻¹⁴. Without the exact flux at equal states the embeddings of HLLE and HLLD
differ by up to 10⁻¹⁴. So no order needs to be measured in 3D, as in M4. Question 3 asks the code
owner to confirm this set.

### How ∇·B is kept and checked

CT keeps the divergence of each cell in exact arithmetic. Each stage adds the round-off of its own
additions. So the check bounds |Σ_a ΔB_a/Δx_a| · min Δx after every step by the start's value plus a
number of ε · max|B| for each stage taken. The number is derived by counting operations, not
measured. Prototype: on the vortex at N = 128, 5·10⁻¹⁴ to 2·10⁻¹³ for the divergence itself after 95
to 190 steps, with |B| up to ¼ in the plane. A bound that grows with the steps needs a change in
ADR-0007's table (question 2).

## The references

### Problems

`reference` uses arithmetic only, so profiles are polynomials or rational functions. γ = 5/3. Below,
f(s) = 16z²(1 − z)² with z the fraction of s.

**In 1D:**

- **Test 2a of RJ,** with B_x = 2/√4π and t = 0.2 on the unit interval:

  | | ρ | v | p | B_y | B_z |
  |---|---|---|---|---|---|
  | left | 1.08 | (1.2, 0.01, 0.5) | 0.95 | 3.6/√4π | 2/√4π |
  | right | 1 | (0, 0, 0) | 1 | 4/√4π | 2/√4π |

  Its solution has seven waves and no rarefaction: a fast shock, a rotational discontinuity and a
  slow shock on each side of a contact. So the exact solution is eight constant states and seven
  speeds. They are written into `reference` as constants, and a test holds each jump to the
  Rankine–Hugoniot conditions, each shock to its compression, and the speeds to their order. That
  needs no iterative solver. The text of RJ that the planner read calls 0.95 and 1 the energy E.
  They must be the pressures: as an energy, 0.95 would leave a negative pressure. Prototype, HLLD on
  40 000 cells: the densities between the waves are 1.4903, 1.4905, 1.6345, 1.4734, 1.309 and 1.309.
  The first two are equal in the exact solution, as a rotational discontinuity does not change ρ.
- **The Alfvén wave of finite amplitude.** B_⊥ = ½(cos φ, sin φ) with tan(φ/2) = f(s), so that the
  cosine and sine are rational; v_⊥ = −B_⊥/√ρ, v_x = ½, B_x = ρ = p = 1. |B| and p are constant, so
  the wave moves at v_x plus the Alfvén speed, 3/2, without changing, however large. It is exact,
  since it satisfies the equations with p* constant.
- **The seven linear waves** on ρ = 1, p = 3/5, B = (1, 3/2, 0), whose speeds are ½, 1 and 2, with
  GS08's eigenvectors (Eq. A.1 of the arXiv version), amplitude 10⁻⁶ and profile f. The entropy wave
  has v_x = 1.

**In 2D and 3D:**

- **The magnetised vortex.** With r the distance to the centre, R = ½, β = 1 − r²/R² inside r < R
  and 0 outside, ω = 4 and κ = 2:
  - v_θ = ωrβ³, B_θ = κrβ³, v_z = ¼β³, B_z = ½ + ¼β³, ρ = 1 + ½β³;
  - p = 1 − ½R²ω²(β⁷/7 + β¹⁰/20) + ½R²κ²β⁷/7 − ½κ²r²β⁶ − ½(B_z² − ¼);
  - the whole moves with (1, ½, 0) from the centre of the unit square to t = ⅛.

  It is exact: d(p + ½|B|²)/dr = (ρv_θ² − B_θ²)/r holds because r dr = −½R² dβ, and v_z and B_z are
  constant along the circles on which everything moves. The faces' averages are differences of
  A_z = κR²β⁴/8. The cells' come from a quadrature with a bounded error, as M4's vortex.
- **The Alfvén wave along (1, 1, 1),** for a moved-correctly check in 3D: a uniform flow (½, ½, ½),
  a field of 1 along the wave, and the 1D profile at s = x+y+z − (3/2 + √3)t with the transverse
  axes (1, −1, 0)/√2 and (1, 1, −2)/√6.
- **The field loop:** the vortex's B_θ with κ = 10⁻³, in a uniform flow (1, ½, 1). B_z must stay
  zero, which GS08 use as a test of the consistency of the edge fields with the fluxes.
- **Every 1D problem,** embedded, and **uniform flow.**

### Checks

**In 1D** they are those of M2 on MHD's contract: finite, determinism, admissible, conservation,
step rule, wave-speed bound, mirror, rotation, translation invariance, outflow, moved correctly,
order and ceilings. The mirror changes the sign of v_x and B_x alone, which is a symmetry since −B
solves the equations when B does. "Wave-speed bound" checks the reported speed of the cells against
|v| + c_f from `reference`'s own formula. It says nothing on the fan.

- **Test 2a:** moved correctly, and the position of each fast shock as M2 does it, from a window
  whose ends lie in constant states.
- **Observed order** on the Alfvén wave to t = ¼, at N = 64, 128 and 256 and 0.9 of the row's limit.
  The end time matters: after a whole period, LLF and HLLE with donor cell or minmod fall below
  their bounds. Prototype, finest ratio:

  | Row | Bound today | LLF, HLLE, HLLD |
  |---|---|---|
  | donor cell | 1.866 | 1.94, 1.95, 1.97 |
  | PLM minmod, SSP-RK2 | 3.482 | 3.59, 3.61, 3.67 |
  | PLM van Leer, SSP-RK2 | 3.732 | 4.00, 4.01, 4.01 |
  | PLM MC, SSP-RK2 | 3.732 | 3.93, 3.92, 3.92 |

- **The linear waves** hold the error of each family of waves. Its ceilings are derived for order 1,
  and measured by ADR-20261215-2128 for order 2, with Fromm's scheme as the anchor on the same
  control code. Prototype, all seven waves at t = ¼, N = 128 and 256: minmod 3.59 to 3.71, van Leer
  3.93 to 4.23 and MC 3.78 to 4.52, with LLF and HLLD.

**In a box** they are M4's, on the contract with faces:

- **∇·B** as above, on every run that has face fields. This is what the property
  `divergence-free` selects (ADR-0042, point 1);
- **the cells' B is the mean of the faces,** bit for bit, after every step;
- **embedding, rotation, mirror and uniform flow,** bitwise, in the cases above;
- **conservation** of ρ, momentum and E, of the cells' B along an inactive axis, and of the sum of
  each face component over the box;
- **order and ceilings** on the vortex at N = 32, 64 and 128. Prototype, finest ratio:

  | Row | Bound today | LLF, HLLE, HLLD |
  |---|---|---|
  | donor cell | 1.866 | 1.888, 1.924, 1.929 |
  | PLM minmod, SSP-RK2 | 3.482 | 3.490, 3.572, 3.638 |
  | PLM van Leer, SSP-RK2 | 3.732 | 4.31, 4.29, 4.36 |
  | PLM MC, SSP-RK2 | 3.732 | 4.35, 4.33, 4.32 |

  SSP-RK3 gives nearly the same. LLF with minmod has almost no margin. The recommended rows leave it
  out (question 5);
- **the wave along (1, 1, 1)** has moved correctly at t = ⅛ and N = 32, by the ratio ½ that Euler's
  has. Prototype, in L1 over all variables: at most 0.22 for donor cell and 0.03 for van Leer, where
  a no-op has 1;
- **the field loop's B_z** stays below a bound counted in ε per stage. Prototype: at most
  7·10⁻¹⁶ of the loop's scale after 652 steps.

**What catches what.** The arithmetic mean of the four faces, instead of E^c, passes the vortex's
order, the loop and ∇·B. Only the embedding catches it: prototype, differences of 2·10⁻³ to 3·10⁻².
A sign error in an edge term keeps ∇·B, and fails the vortex. A scheme that takes the cells' B from
the fluxes passes the vortex's order, perhaps, and fails ∇·B and the mean.

**What no reference covers:** strong shocks in several dimensions, where part 2's benchmarks belong,
and a rarefaction in 1D. RJ's 1a and 1b have rarefactions; an exact solution through one needs an
integration, so it is left out until something asks for it.

## Rules that bite

- **Reading a corner.** ADR-0003 allows three ways to read data in a kernel, and ADR-0043, point 6,
  leaves the edge terms to an exception of their own. `m5-corner-field` writes that ADR. It needs no
  raw index: the kernel is a loop over zipped rows, as every row kernel is. What is new is that it
  reads rows from several pools, of up to four neighbouring rows of cells, which a struct names.
- **No allocation after init,** on any thread. Every pool of this plan is allocated in init.
- **Existing results keep their bits.** No task here should need `changes-results`.
- **`reference` uses arithmetic only,** and tolerances live only in `thresholds.rs`.
- **A frozen trait list.** The trait for the normal field is new, so `m5-mhd-system` edits
  ADR-20261225-0807 in the same PR.

## Sessions

The four `m5-reference-*` tasks are references (ADR-0007): a session that claims one claims no other
task of this plan but a reference. The other tasks do not edit `crates/reference/`.

## Order

```
m5-mhd-system ──┬── m5-hlld
                └── m5-corner-field
m5-reference-exact, m4-shallow-combinations ── m5-reference-contract ── m5-reference-rows
m5-reference-rows ── m5-reference-box
m4-example, m5-hlld, m5-reference-rows ── m5-mhd-1d
m5-mhd-1d, m5-corner-field, m5-face-ghosts, m5-reference-box ── m5-ct-one-block
m5-ct-one-block ── m5-ct-blocks ── m5-ct-restart ── m5-mhd-example
```

- **Can start at once:** `m5-face-ghosts`; and `m5-mhd-system` and `m5-reference-exact`, once the
  code owner has decided question 1 for the first and question 4 for the second. `m5-hlld` and
  `m5-corner-field` follow before M4 ends.
- **The solver tasks** run in series: they share `time_loop.rs`, `problem.rs` and the tests.

## Tasks

Acceptance tests are named `<crate>::<module or test file>::<test>`. Every PR needs the reviewer
app's approval; the table names what it needs beyond that.

| Task | Code owner's approval | Label |
|---|---|---|
| `m5-mhd-system` | yes: ADR-20261225-0807, ADR-0036 | none |
| `m5-hlld` | no | none |
| `m5-corner-field` | yes: a new policy ADR, ADR-0003, ADR-0043 | none |
| `m5-face-ghosts` | no | none |
| `m5-reference-exact` | yes: `crates/reference/` | none |
| `m5-reference-contract` | yes: `crates/reference/`, ADR-0042 | perhaps `changes-tests` |
| `m5-reference-rows` | yes: `crates/reference/` | perhaps `changes-tests`: tests that count the table |
| `m5-reference-box` | yes: `crates/reference/`, ADR-0007, ADR-0042 | none |
| `m5-mhd-1d` | no | none |
| `m5-ct-one-block` | no | none |
| `m5-ct-blocks` | no | none |
| `m5-ct-restart` | no | none |
| `m5-mhd-example` | no | none: new hash lines only (ADR-20261217-1026) |

A task that edits an existing test asks for `changes-tests` only if `cargo xtask test-integrity`
reports the edit.

### m5-mhd-system

`kernels::mhd` (new): the state, the conversions, the physical flux, the fast speed, admissibility
and the bounds of "Bounds on the wave speeds", behind the traits of ADR-20261225-0807.

- **The fast speed:** c_f² = ½(s + √(d² + 4a²b_⊥²)) with s = a² + (b_x² + b_⊥²) and d = a² − (b_x² +
  b_⊥²), where a² = γp/ρ and b = B/√ρ. This form has no cancellation under the root.
- **The normal field:** a trait with one function, which returns a face-frame state with the given
  normal field. MHD alone implements it.
- **MHD joins** `crates/kernels/tests/equation_systems.rs`, as M3's plan says, in a test of its own
  name over the same checks.
- **The ADRs,** by the answer to question 1: ADR-20261225-0807 gains the trait in its list, its
  point 3 says what MHD's bounds are proven for, and point 10 no longer calls them open. ADR-0036,
  point 2, names BKW beside Guermond and Popov.
- **Before coding,** the session reads BKW's Proposition 3.2 and checks the formula above.
- **Tests:** conversions on dyadic states; the flux against hand-computed values along every normal;
  the fast speed where B_⊥ = 0, where B_x = 0 and where a = b; the bounds at B = 0 and between equal
  states; their mirror symmetry, bitwise; and that they hold fast shocks built from the jump
  conditions.
- **Out of scope:** HLLD, and any change to a generic solver.

### m5-hlld

`kernels::mhd::hlld` and `kernels::mhd::exact_at_rest` (both new).

- **HLLD** is MK's solver over the bounds of `m5-mhd-system`, written so that the mirrored problem
  gives the mirrored flux bit for bit, as HLLC's is. Its checks go into the flag
  (ADR-20261215-1518): the middle speed lies inside the fan, the star densities are positive, and
  the flux is finite.
- **The session reads MK itself,** for the formulas and for the test of the degenerate star state.
  The planner could not, and wrote the prototype from memory and later papers.
- **`ExactAtRest<R>`** as in "Riemann solvers". Its flag is that of R, so a fault still shows.
- **Tests:** each of the six regions of the fan; an isolated contact and an isolated rotational
  discontinuity get the exact flux, up to rounding; B_x = 0; the degenerate star state; mirror and
  consistency; and `ExactAtRest` over HLLE and HLLD gives the bits of the physical flux.

### m5-corner-field

`kernels::constrained_transport` (new), with three row kernels, and the ADR for them.

- **The edge field** of a row of edges, from a struct that names its rows: the two transverse fluxes
  and the mass flux on the faces below and above the edge, for a and for b, and the cells' E_c in
  the four rows around it. Along x, two of them are the same row shifted by one, as
  `FaceFluxes::along_row` does it.
- **The update** of a row of faces by one edge difference, and **the mean** of two faces.
- **The ADR,** a policy one (`cargo xtask adr new --policy constrained-transport`), since it makes
  the exception that ADR-0003 foresees: the edge kernel's rows, the formula with its order of
  operations, the storage and the exchange. ADR-0003 and ADR-0043, point 6, point to it.
- **Tests:** the formula against GS05's Eq. 42 computed by hand on dyadic numbers; data uniform
  along either axis give the 1D flux bitwise; swapping sides mirrors the result bitwise; a mass flux
  of zero takes the mean; the update of a small box of faces from arbitrary edge fields leaves the
  divergence of each cell at zero, exactly, on dyadic numbers; and one test per assertion.

### m5-face-ghosts

Layers of a face component in `mesh::ghost` ("Blocks and threads").

- **The layer** across an axis b ≠ a of a pool that holds component a takes the n + 1 faces of the
  block along a: the interior positions and the first ghost slot after them. Its extent along the
  third axis is as for cells. It serves `Exchange`, `layer_pack`, `layer_unpack` and `layer_values`,
  `PeriodicFill` and `OutflowFill`. The caller says what the pool holds: cells, or faces along a
  given axis. A layer of component a across a is refused.
- **Cells keep their layers,** and existing calls their results.
- **Tests:** as for the cells (`m4-block-exchange`), a domain of distinct face values, cut into
  blocks, has the transverse ghosts of one block over the whole domain, the row of the upper face
  included, in 2D and 3D, for each component, with periodic and outflow boundaries; and the upper
  face itself keeps its value.

### m5-reference-exact

`reference::mhd` (new): the exact solutions of "Problems" that need no contract.

- **Test 2a of RJ:** the eight states and seven speeds, with the self-tests that "Problems" names,
  the exact cell averages, and the comparison with RJ's published table to its printed digits. **The
  session needs the published paper** (ApJ 442, 228). The preprint has no tables, and the planner
  could not read the published ones. If the session cannot either, it stops and asks (question 4).
- **The Alfvén wave** and **the linear waves,** with their averages. Self-tests: each eigenvector
  satisfies A R = λR with the flux Jacobian taken by hand, and the finite wave satisfies the balance
  laws over a cell and a time interval up to the quadrature's error.
- **The fast speed** by `reference`'s own square root, independent of `kernels`.
- It adds no variant to `System`, so nothing else in `reference` changes.

### m5-reference-contract

MHD's 1D contract and the checks on it, as `m2-reference-contract` did for Euler.

- **`System::Mhd`,** with eight variables and up to three active axes, and `divergence_free` in
  `Properties`, which selects the ∇·B check in `m5-reference-box`.
- **The checks** of "In 1D", but for order and ceilings. Those that Euler has are the same code.
- **ADR-0042, point 2,** by the answer to question 4.
- **Positive control:** donor cell with Rusanov's flux.
- **Negative controls:** a flux without the magnetic tension fails test 2a; a wave speed that leaves
  out B fails the wave-speed bound; a mirror that leaves B_x alone fails; a scheme that takes the
  x field as normal on every axis fails the rotation; a problem whose B_x varies cannot be made.

### m5-reference-rows

The rows of question 5 in `combinations::TABLE`, and what they claim.

- **Controls** with donor cell and PLM, LLF, HLLE and HLLD, written in `reference` independently of
  `kernels`, from the papers.
- **Order and ceilings** on the Alfvén wave and the linear waves.
- **The Courant limit** is derived as Euler's is: in the linearised scheme each family of waves k
  has a dissipation D_k with |λ_k| ≤ D_k ≤ the fastest speed. For HLLD the session shows it for the
  slow waves, which HLLD does not resolve. If it cannot, the row's limit is what it can show, and
  the PR says so.
- **The names** are `MHD`, `HLLD` and M0b's. The rows' solver is called HLLE or HLLD, and the doc
  comment says that `ExactAtRest` wraps it.
- **The solver has no MHD yet.** A row without a combination fails no test, as in M2.

### m5-reference-box

MHD in `reference::multi_axis`: the contract with face averages, and the checks of "In a box".

- **The contract** hands a scheme the cells' averages and those of the faces of each active axis,
  and gets both back after every step.
- **The bound on ∇·B** is derived in its doc comment. ADR-0007's row changes by the answer to
  question 2, and ADR-0042, point 4, by the answer to question 3.
- **Positive controls** with CT, for every row.
- **Negative controls:** the arithmetic mean of the faces fails the embedding; an update of the
  faces' field by the cells' fluxes fails ∇·B; edge fields with the wrong sign for one axis fail the
  vortex; a scheme that sets no mean fails that check; a control with a flux that is only
  approximately consistent fails the embedding.
- The vortex's ceiling and the moved-correctly check of the 3D wave are public on averages, for
  `m5-mhd-example`.
- **If a row falls below its bound** with the session's own control, the session stops and reports
  it. The profile must then change, not the bound.

### m5-mhd-1d

MHD in the solver along one axis.

- `Variables` for MHD, the combinations of the table's rows, and `solver::mhd`. The time loop calls
  the trait for the normal field only where the system has one, so the other systems' code does not
  change.
- **Init refuses** a normal field that varies, with its cell, and more than one active axis until
  `m5-ct-one-block`.
- `crates/solver/tests/mhd_reference.rs` (new): every combination against its row.
- The PR reports the suite's time in CI.

### m5-ct-one-block

Constrained transport along two and three axes, on one block.

- **The pools, the stage and the initial field** of "Numerics". Phase 3 of ADR-0038 is no longer
  empty. Init refuses a divergence above the bound, and names the cell.
- **Fluxes over one more layer** in the transverse directions, for MHD only.
- **Several blocks, checkpoints and restart** are refused for MHD with face fields, by name, until
  the next two tasks bring them.
- `crates/solver/tests/mhd_multi_axis_reference.rs` (new): every combination against the box checks
  of its row, in several test targets if one would exceed Bazel's limit. The session reuses whatever
  `m4-multi-axis` settles for its own suite. The PR reports the time.
- **`docs/ARCHITECTURE.md`** § 3.4, § 4(c) and § 7.4 say what CT does and which bitwise tests hold.

### m5-ct-blocks

Face fields on many blocks and threads: the exchange of "Blocks and threads", over the exchanges
that `m4-blocks` and `m4-threads` build, the buffers in the run's memory budget, the assertion on
shared faces, and NaN in the face ghosts.

**The decomposition test** gains MHD in 2D and 3D: the vortex and the 3D wave give the same bits for
one block and for several shapes of block, with 1, 2 and 3 threads, with periodic and outflow
boundaries, and with the blocks in a shuffled order. Shared faces are compared too.

### m5-ct-restart

The face fields in outputs and checkpoints. `ndf` has the centrings `face_x`, `face_y` and `face_z`
already, with one more value along their axis; the solver's writers use only cell centres today.

- **A checkpoint** holds the cells and the faces of each block. A restart continues bit for bit,
  with other numbers of threads too. It refuses a file without the faces, or one in which a cell's B
  is not the mean of its faces, by name.
- **Other outputs** hold the cells' B. They hold the faces when the configuration asks.
- **The largest |∇·B| · Δx** joins the `scalars` file of an MHD run with face fields.

### m5-mhd-example

The example `mhd`, with a configuration for each of its problems: a shock tube with free left and
right states (RJ's test 2a, and their test 5a, which is Brio and Wu's with γ = 5/3 in place of 2,
without a reference), the vortex, the field loop, and the Alfvén wave in 3D.

- Tests through `solver::cli::execute`, on several blocks and threads: the vortex meets its row's
  public ceiling, and the 3D wave passes the public moved-correctly check.
- **The determinism hash** gets problems in 1D, in 2D, and in 3D on several blocks and threads.
  Together they run each of the rows' solvers, limiters and integrators. A new test holds the set to
  that, since the test of the other systems asks only for HLLD, and for nothing while MHD has no
  problem. Existing lines do not change.

## Part 2

Its plan will hold these, with what is known today:

- **VL2 with reconstruction per stage,** which M0b (its question 1) and M2 left for M5: a donor-cell
  predictor of half a step and a corrector with PLM. The integrator's table then names a
  reconstruction per stage. It waits for CT, since its edge fields come at the half step.
- **Benchmarks with stored data** (ADR-0042, point 5): Brio–Wu, Orszag–Tang, the rotor, the MHD
  blast and the field loop, compared with pinned Athena++. Brio and Wu's γ is 2, above what part 1
  accepts, so part 2 either runs both codes at 5/3 or widens the range. They need a tool that makes
  the data and its provenance, which does not exist yet.
- **Linear waves in 3D against pinned Athena++** on a uniform grid with VL2, if question 4 is
  answered so. Its published thresholds belong to runs with static refinement, so nami can run those
  no earlier than M8.
- **Positivity:** first-order flux correction for low-β flows, and what a proof in several
  dimensions needs. For schemes like these, Wu 2018 shows that a discrete divergence-free condition
  is necessary for positivity.
- **Speed:** the cost of CT's extra layer of fluxes on small blocks, of the select, and of the
  pools.

## Sources

- **GS05:** Gardiner & Stone 2005, J. Comput. Phys. 205, 509, arXiv:astro-ph/0501557. Read.
- **GS08:** Gardiner & Stone 2008, J. Comput. Phys. 227, 4123, arXiv:0712.2634. Read.
- **BKW:** Bouchut, Klingenberg & Waagan 2010, Numer. Math. 115, 647. Read; part I (2007) not.
- **RJ:** Ryu & Jones 1995, ApJ 442, 228. The preprint was read; the tables of the published version
  were not accessible.
- **MK:** Miyoshi & Kusano 2005, J. Comput. Phys. 208, 315. **Not accessible.** What this plan says
  of it comes from memory and from later papers that quote it.
- **Positivity:** Wu 2018, arXiv:1802.02278, whose Remark 2.13 says that the usual Lax–Friedrichs
  speed may not bound the Riemann solution's speeds where there are fast shocks; Wu & Shu 2019,
  arXiv:1807.11467, whose speeds make HLL positive too. Read in part.
- **Athena++'s `mhd_linwave.py`,** on its master branch, read on 2026-12-31: thresholds for VL2 with
  second-order reconstruction, HLLD and Roe, on sinusoids in 3D on 32 × 16 × 16 and 64 × 32 × 32
  cells. Every run that it holds to a threshold has static mesh refinement, with regions set in
  `athinput.linear_wave3d`.
- **Derived here,** and checked only by the prototypes: the vortex, the rational profile of the
  Alfvén wave, the bitwise order of E^c, and the convexity argument for widened bounds.
- **Not measured:** the time of the reference suite, and the cost of the select.

## Open questions for the code owner

1. **What MHD owes on its wave speeds.** ADR-0036, point 2, and ADR-20261225-0807, point 3, ask each
   system for a proof that its speeds hold every wave of the Riemann fan. Euler and shallow water
   have one. The planner found none for MHD, for any formula, and one paper that says the usual
   speed is not always a bound. It decides `m5-mhd-system`.
   - (a) **BKW's speeds, and an exception for MHD in both ADRs:** its speeds are proven to keep
     density and pressure positive with LLF and HLLE in 1D, not to hold the exact fan. Pro: a
     published proof of what the rule is for; arithmetic and square roots only; at B = 0 they missed
     the exact fan less often than (b), in one sample of random states about 11 % against 18 %. Con:
     the rule becomes weaker for one system; two more square roots per side; BKW prove nothing for
     HLLD, nor in several dimensions.
   - (b) **The usual estimate,** min(u) − max(c_f) and max(u) + max(c_f), with the same exception.
     Pro: the simplest and cheapest, and a common choice for HLLD. Con: the planner found no proof
     of positivity for it with LLF or HLLE.
   - (c) **Keep the rule and derive a proof first.** Pro: one rule for all systems. Con: research of
     unknown length, and M5 waits for it.

   Recommendation: (a).

2. **How exact ∇·B must stay.** ADR-0007's table asks for invariants, ∇·B among them, "exact or a
   few ULP". CT keeps ∇·B exactly in exact arithmetic, but each stage adds round-off, so after n
   steps no fixed number of ULP holds. The lake at rest had the same problem, and its row now allows
   a few ULP a step. It decides `m5-reference-box`.
   - (a) **A few ULP of the largest |B| per step,** with the number derived by counting operations.
     Pro: a bound that a correct scheme always meets, and that any real fault breaks by many orders
     of magnitude. Con: on long runs the bound is far above what is measured.
   - (b) **A fixed number of ULP** over the short runs of the references. Pro: ADR-0007 stays as it
     is. Con: the number would be measured, not derived, and a finer grid would break it.

   Recommendation: (a).

3. **Which bitwise tests CT must pass.** ADR-0042, point 4, and `docs/ARCHITECTURE.md` § 7.4 leave
   CT out until this plan shows how they hold. A prototype passes all that M4 asks of cell-centred
   schemes. The price is a comparison at each face, which returns the exact flux where both states
   are equal, for HLLE and HLLD in MHD only. It decides `m5-hlld`, `m5-corner-field` and
   `m5-reference-box`.
   - (a) **The same bitwise tests as M4:** every 1D problem along each axis and embedded in 2D and
     3D, and a 2D problem from (x, y) to (y, z) and embedded in 3D. Pro: one rule for all systems.
     The checks need no tolerance, and the order in 2D carries over to 3D. The embedding is the only
     check that catches the simplest wrong edge field. Con: the comparison costs time at every face,
     not measured; and the edge formula's order of operations is fixed.
   - (b) **Only the rotation bitwise, the embedding to round-off.** Pro: no comparison at the faces.
     The embedding still catches the wrong edge field, whose error is above 10⁻³. Con: a tolerance
     that must be derived and grows with the steps, and an exception for CT in ADR-0042.

   Recommendation: (a). Part 2 measures the cost, and (b) stays possible then.

4. **What anchors MHD.** ADR-0042, point 2, names "Ryu–Jones Riemann problems and linear waves
   against Athena++'s published thresholds". Two things stand in the way. The thresholds that
   Athena++ publishes belong to runs with static mesh refinement, VL2 and sinusoids, on 3D grids of
   up to 64 × 32 × 32 cells. nami gets refinement in M8 and VL2 in part 2, and `reference` has no
   sine. And the planner could not get Ryu and Jones's printed tables. It decides
   `m5-reference-exact` and `m5-reference-contract`.
   - (a) **In part 1, the Ryu–Jones test 2a against the printed table, and linear waves against
     their exact solution** with GS08's published eigenvectors. Part 2 compares nami with pinned
     Athena++ on a uniform grid, with VL2 in both. The published thresholds wait for M8. ADR-0042,
     point 2, says so. Pro: published numbers and published eigenvectors, and an exact solution is a
     sharper test than another code's threshold. Con: until part 2, no number from another MHD code
     is used. If the session cannot get the paper, you or someone with access has to supply the
     table of test 2a.
   - (b) **Athena++'s published thresholds in part 1, on a uniform grid.** Pro: closest to ADR-0042
     as written. Con: they were set for another grid, so passing or failing them says less than it
     seems; and VL2 and a sine for `reference` must come first, so CT waits for both.
   - (c) **Without the printed table,** the jump conditions alone hold test 2a. Pro: needs no paper.
     Con: the anchor would then be the planner's and session's own solution. The jump conditions
     check it, but nothing published does.

   Recommendation: (a).

5. **Which combinations the solver offers.** Each is a named type, a row and a run of the suite.
   M4's suite in 2D and 3D needs some 45 minutes of CPU time for 35 rows, as reported from its
   unmerged branch. MHD has eight variables and more work per face. It decides `m5-reference-rows`
   and `m5-mhd-1d`.
   - (a) **11 rows:** donor cell and forward Euler with LLF, HLLE and HLLD; PLM with each of the
     three limiters, HLLD and each of SSP-RK2 and SSP-RK3; PLM van Leer with LLF and with HLLE under
     SSP-RK2. Pro: every component runs, HLLD in every pairing, and about half the suite's time of
     (b). Con: a user cannot pair LLF or HLLE with minmod, MC or SSP-RK3.
   - (b) **21 rows,** paired as Euler's. Pro: the same choice as for Euler. Con: twice the time; and
     PLM minmod with LLF passes its order on the vortex by 3.490 against 3.482, which a small change
     could break.

   Recommendation: (a). A row can be added later in a small PR.
