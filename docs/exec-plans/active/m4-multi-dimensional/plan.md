# Plan M4, part 1: Euler and shallow water in 2D and 3D, on many blocks, with threads

## Goal

M4's row in `docs/ARCHITECTURE.md` § 2 reads "Unsplit multi-dimensional integration, block boundary
exchange, the first performance comparison with Athena++", for Euler and shallow water in 2D and
3D, with many blocks and threads. That is too much for one plan, so M4 has two parts.

**Part 1, this plan, makes it correct:**

- several active axes at once: Euler along up to three, shallow water along x and y;
- a uniform root grid of blocks, whose keys and order are those of ADR-0038's tree, with the
  exchange of ghost cells between blocks;
- threads, with the same bits for any number of them (ADR-0039, point 5);
- conservation totals that do not depend on the order of the blocks (ADR-0039);
- HLLC for shallow water, which M3's question 3 put here;
- the references for all of it, before the features they test.

**Part 2 makes it fast.** It gets its own plan, drafted once `m4-multi-axis` is on `main`. M2's
open question 1 asks that its choices be "measured on nami's own 3D kernels", and those are what
part 1 builds. "Part 2", below, lists what it holds.

**Out of scope of both parts:**

- advection and Burgers in more than one dimension: they stay 1D, and init keeps refusing a second
  active axis for them;
- refinement (M8): the table of 56 neighbour slots, levels above 0, flux correction between levels;
- reflecting and inflow boundaries, and a boundary type per face: M4 keeps one type for the domain;
- VL2, PPM, and positivity corrections;
- the benchmark regressions of ADR-0042, point 5, such as Kelvin–Helmholtz and double Mach
  reflection. They need stored data from another code, and so a tool that does not exist yet;
- more than one process (M7), and communication that overlaps with computation (M7).

"Open questions", at the end, holds three questions to the code owner. All are decided, as the plan
recommended, and none is open.

**Two small tasks came with the decisions:** `ghost-nan-fill`, and `geometric-source-removal`, which
the interface review of M3 asks for.

## What waits for M3

| M3 task | What waits for it | Why |
|---|---|---|
| `m3-reference-rows` | the references, `m4-reference-*` | they share `reference`'s files |
| `m3-hydrostatic` | `m4-shallow-hllc` | the solver goes inside `Hydrostatic<R>` |
| `m3-combinations` | `ghost-nan-fill`, `m4-multi-axis` | they share `time_loop.rs` |
| `m3-interface-review` | `m4-multi-axis`, and all solver tasks after it | below |
| `m3-example` | `m4-exact-totals`, `m4-multi-axis`, and all solver tasks after them | they share `cli.rs`, `shallow.rs` and hashes |

**The interface review** ends in an ADR on the traits of an equation system, such as the source
term's, which M4 calls once per axis. So no task that adds such calls to the solver starts before
the maintainer has accepted that ADR. Its draft asks for one change to the code:
`Coordinates::geometric_source` goes. That is `geometric-source-removal`, and no other task waits
for it.

**Nothing waits for the review in** the keys, the block tree, the exchange, the thread team, the
exact sum and the references: none of them uses a trait of an equation system. `m4-shallow-hllc`
implements `RiemannSolver` once more, as other solvers do already, so a change of that trait would
reach it like them.

**Can start at once:** `m4-morton-keys`, `m4-exact-sum` and `m4-shallow-hllc`, whose
`m3-hydrostatic` is on `main`.

## Numerics

"Prototype" marks a number measured with a throwaway Rust program of the scheme described here,
which is not in the repository. Those numbers show that the checks are feasible. They are no
thresholds: each task derives or measures its own.

### Several axes

- **Unsplit** (ADR-0036, point 1). In each stage, the fluxes along every active axis a come from
  the same stage state, and then

  U′ = U − Σₐ (βΔt/Δxₐ) ΔₐF + Σₐ (βΔt/Δxₐ) Sₐ,

  where Sₐ is the source along a in units of a flux difference (M3). The conversion to primitive
  variables happens once per stage. The differences are applied one axis after another, in the
  order x, y, z, and then the sources in the same order.
- **1D keeps its bits.** With one active axis these are the operations of today, in their order.
- **The lake at rest.** The sources follow all the flux differences, as today. At rest the
  momentum along a is zero, only axis a changes it, and ΔₐF and Sₐ cancel as M3 shows. So the
  balance holds per axis, and M3's bound per step holds with one term for each active axis.
- **Time step.** Δt = ν · min over cells and active axes of Δxₐ/sₐ, with sₐ = |uₐ| + c (ADR-0036).
  It is computed as the least over a of νΔxₐ/max sₐ, which is today's expression on one axis.
- **Courant limit.** A run with d active axes may use at most the row's `courant_limit` divided by
  d. Init refuses more, and names the key, the limit and the axes.
  - **Why.** For forward Euler, U′ = (1/d) Σₐ [U − d (Δt/Δxₐ) ΔₐF]: the mean of d updates in 1D,
    each at d times the Courant number. So each bracket is within what the row proves in 1D when
    dν is at most the row's limit.
  - **What it proves.** A row of a system proves its limit on the linearised equations, field by
    field, and the axes do not share their fields. They do share a symmetriser. In symmetrised
    variables each bracket weighs the averages (donor cell) or the face states (PLM) by symmetric,
    positive semi-definite matrices A_k that add to the identity, and |Σ A_k u_k|² ≤ Σ u_k·A_k u_k.
    Summed over the cells of a periodic grid, that gives:
    - donor cell: Σ|U′|² ≤ Σ|U|², so the linearised scheme is stable in L2;
    - PLM: Σ|U′|² is at most the sum over the cells of the mean of |face state|² over a cell's 2d
      face states. It bounds a stage by its face states, not by the averages, so it is no proof of
      stability.
  - **What it does not prove.** No bound holds cell by cell, as one does in 1D for each field: at a
    single cell the norm can grow. Nor does anything follow for the nonlinear scheme at a strong
    shock, which holds in 1D too. The runs of the references are the evidence there.
    `m4-reference-contract` writes this derivation beside the limit.
  - **What it costs.** PLM may use ν ≤ ¼ in 2D and ν ≤ ⅙ in 3D. The limit is what the argument
    supports, not the largest stable ν. A larger one would shorten the time to solution and needs a
    better proof, which can come later without changing anything else.
- **HLLC for shallow water** keeps HLLE's flux F_h and F_hu for the depth and the normal
  momentum, and takes the transverse velocity from upwind: F_hv = F_h v_L where F_h ≥ 0, else
  F_h v_R. That is HLLE with the contact wave restored: the middle speed is F_h over HLLE's
  middle depth, so it has the sign of F_h. It divides by nothing new, its bed flux stays zero, and
  a jump in v at rest does not smear. Prototype: with PLM, its errors on the two waves of "The
  references" equal, to the four digits printed, those of an HLLC with Euler's formula for the
  middle speed.

### Blocks

- **The root grid** is uniform at level 0. The configuration gives the cells of the domain and of a
  block along each axis. Blocks must divide the domain along each axis, and a block has at least the
  ghost width of cells along an active axis. Init refuses the rest by name.
- **Order.** The blocks are sorted by their Morton keys (ADR-0038, point 2). A neighbour is found
  by arithmetic on the key and a binary search.
- **Exchange** goes axis by axis, x, then y, then z. Along each axis a block takes the layer of its
  neighbour's cells next to the face, over the neighbour's whole transverse extent, ghost cells of
  the earlier axes included. So edges and corners fill with face neighbours alone, with the bits
  that one block over the whole domain gets. A face on an outflow boundary is filled in its axis's
  turn, as today.
- **Same bits as one block.** A block's update depends on its own cells and ghost cells, the time
  step is a minimum, and the totals are exact. So the results are those of one block, bit for bit.

### Totals

ADR-0039 replaces `sum_compensated` by an exact, order-independent accumulator for the conservation
totals. Of the kinds it cites, this plan takes Neal's small superaccumulator (arXiv:1505.05571): a
fixed array of integer limbs that together hold every finite `f64`. Adding a value is integer
arithmetic, so the order does not matter. The sum is rounded once, to the nearest `f64`.

The totals go to the `scalars` file, which the determinism hash covers. `sum_compensated` is nearly
exact, so most totals keep their bits, but one that cancels to round-off may not. **Not measured:**
whether an existing hash line changes.

### Threads

This is the design that the code owner chose in question 1.

- **One program on every thread.** `std::thread::scope` creates the threads once, and each runs
  the same time loop over its own contiguous range of blocks. Each allocates its own pools and
  writes them first (ADR-0039, point 2). One thread is the calling one, so a run with one thread
  creates none and waits for nothing.
- **What they share** is one object, the team:
  - a `Barrier`;
  - the largest signal speed along each active axis: the bits of a finite, non-negative `f64` order
    as the values do, so an atomic maximum of integers gives it;
  - the round in which a thread first failed, if one has, so that all stop at the same place;
  - the sum of the totals' limbs, with wrapping integer addition;
  - buffers of `AtomicU64` for the ghost layers between blocks on different threads.
- **The ghost exchange.** For each axis, every thread copies the layers that others need into the
  buffers, all wait, and every thread copies out what it needs. The atomics need no ordering of
  their own (`Relaxed`), since the barrier orders the phases.
- **Blocks on the same thread** exchange through the buffers of `mesh::ghost::Exchange`, one layer
  for each block, because `Pool` lends its blocks only in a walk over all of them. `m4-blocks` takes
  these buffers out of the run's memory budget. If part 2 measures that the second copy matters,
  `Pool` gets an accessor for two slots then, and `Exchange`'s interface can stay.
- **Outputs.** Thread 0 writes them. Where it needs a block of another thread, it asks through
  the team, the owner packs the block into a shared buffer, and the others serve until it is done.
  The output kinds and their writers do not change.
- **A panic must not hang the run.** `Barrier` has no poisoning. So the waits are numbered, and
  every thread counts its own. The mark of a failure holds the number of the wait that ends the
  phase it happened in, and the least of two marks wins.
  - A thread that panics in the phase before wait k marks k, and a guard, dropped while it unwinds,
    makes wait k in its place. A thread with an error marks k too, and goes on to wait k.
  - After wait k, a thread stops if the mark is at most k. It ignores a mark of a later wait: it
    was late to look, and a thread that stopped there would leave the guard waiting for ever.
  - The run ends with a closing wait, and a look at the mark, that every thread still running makes
    after its own work. So the last phase ends in a wait too.
  - So every thread makes wait k and none makes a later one. A thread that stops makes no further
    wait, its guard included.
- **No allocation after init.** Prototype on Linux: barrier and atomics allocate nothing in 2000
  exchanges after the first. On other systems the standard library may create a lock on its first
  use, so init ends with one wait and one exchange.

**The prototypes behind this.** Safe Rust refuses to let one scoped thread read cells that another
holds through `&mut`, whatever the barrier does (error E0502). Passing the blocks through channels
instead allocates again at moments that nothing fixes: 7 times in the first segment, then 0, 1 and
1 times, then never in 2000. A copy of 40 960 values through relaxed atomics took 21 µs, against
6 µs for a plain copy.

## The references

### Problems

Each new problem is periodic on the unit square or cube. A profile is a polynomial, since
`reference` uses arithmetic only.

- **The moving vortex,** in 2D, for both systems. With r the distance to the centre, R = ½ and
  B = 1 − r²/R² inside r < R, else 0:
  - the flow turns about the centre with v_θ = ω r B³, ω = 4;
  - Euler: ρ = 1 + ½B³, p = 1 − ½R²ω²(B⁷/7 + B¹⁰/20), γ = 7/5;
  - shallow water: gh = 1 − ½R²ω² B⁷/7, over a flat bed at 0;
  - the whole moves with the uniform velocity (1, ½), from the centre of the square to t = ⅛.

  It is exact: dp/dr = ρv_θ²/r, or g dh/dr = v_θ²/r, holds because r dr = −½R² dB, and a uniform
  velocity only moves the solution. Every wave of the system takes part, along both axes. It has
  no known formula for the cell averages, so they come from a quadrature with a bounded error.
- **The oblique wave,** in 2D to t = ⅛, with f(s) = 16z²(1 − z)² and z the fraction of s:
  - Euler: ρ = 1 + ⅛ f(x + y − 3t/2), at velocity (1, ½) and p = 1/γ;
  - shallow water: velocity (½, ½) + ⅛ f(x + y − t)(1, −1), at h = 1/g over a flat bed.

  It is linear advection, so Fromm's scheme has a derived error on it (Checks). The averages of f
  over a cell are differences of its second antiderivative.
- **The oblique wave in 3D,** for Euler, to t = ⅛: ρ = 1 + ⅛ f(x + y + z − 2t), at velocity (1, ½,
  ½). It is the one moving problem that varies along all three axes.
- **The lake at rest over a hill:** M3's lake over a bed that varies along x and y.
- **Every 1D problem of M2 and M3,** embedded in 2D, and M2's in 3D too.

### Checks

From `m4-reference-contract`, on every row of the two systems. Whatever runs in 3D or along z is for
Euler only, since shallow water has no axis z:

- **finite, determinism, admissible, conservation,** as in 1D. The margins count the roundings of
  each axis;
- **step rule and wave-speed bound,** over all active axes;
- **1D embedded in 2D and 3D** (ADR-0042, point 4): the run in a box with 4 cells along each
  transverse axis has the bits of the 1D run at the same ν. ADR-0042 lets the test fix Δt. That is
  not needed: the 4 transverse cells are at least 8 times as wide as the others, so their axes never
  set Δt, and the check asserts that both runs took the same steps;
- **2D embedded in 3D,** in the same way, for Euler;
- **rotation.** Every embedded 1D problem runs along each axis, with the same bits. A 2D problem in
  the plane (x, y) has the same bits in (y, z), for Euler. In (z, x) it differs by round-off,
  because the update adds the axes in the order x, y, z. There the vortex is checked against its
  exact averages only (question 3);
- **mirror** along each axis;
- **uniform flow,** in 3D for Euler and in 2D for shallow water, stays bitwise as it is, on every
  row. Every flux difference is exactly 0, so only the integrator's combination could move a value.
  It is exact for forward Euler and SSP-RK2. SSP-RK3's weights ⅓ and ⅔ are rounded, so it moves some
  constants by an ulp and returns others exactly. The check uses a state whose conserved values it
  returns exactly, and asserts that first. Prototype: ρ = 0.7, velocity (1, ½, ¼), p = 1 and
  γ = 7/5 is one for Euler, and h = 1, velocity (0.3, 0.7) and b = 0.1 for shallow water;
- **lake at rest over a hill,** with M3's bound per step and active axis.

From `m4-reference-vortex`:

- **observed order** on the vortex, for every row, at N = 32, 64 and 128 cells along each axis
  (question 2). The runs use 0.9 of the limit: ν = 0.45 for donor cell, 0.225 for PLM.
  Prototype, the error ratio of the finest pair:

  | Row | Bound today | Euler: LLF, HLLE, HLLC | Shallow water: LLF, HLLE, HLLC |
  |---|---|---|---|
  | donor cell | 1.866 | 1.89, 1.92, 1.92 | 1.88, 1.92, 1.92 |
  | PLM minmod | 3.482 | 3.52, 3.60, 3.65 | 3.61, 3.67, 3.70 |
  | PLM van Leer | 3.732 | 4.46 to 4.56 | 4.40 to 4.48 |
  | PLM MC | 3.732 | 4.49 to 4.51 | 4.33 to 4.36 |

  The margin of LLF is thin. The profile was chosen for it: with R = 0.4 and ω = 5, LLF with minmod
  gives 3.34 and fails;
- **error ceilings** for order 2 on the vortex, measured by ADR-20261215-2128. Rows of order 1 have
  none: no error term is derived for the vortex, and that ADR does not let theirs be measured. Their
  ceilings in 1D stay. In 2D the embedding check carries them over bit for bit. In 3D the limit is
  below the ν of the runs with a ceiling, so there the check gives equality with a 1D run that
  has none;
- **the ceilings' anchor** (that ADR, point 3) is Fromm's scheme on the oblique wave, on the same
  control code. Its derived error is t(u + v)Δx²‖f‴‖₁/12 times the wave's amplitude in each
  conserved variable for SSP-RK3, and (1/12 + μ²/6) in place of 1/12 for SSP-RK2, with
  μ = (u + v)Δt/Δx. Prototype at N = 128: 0.98 to 1.05 times the derived error, for both systems
  and every flux.

**What catches what.** A scheme that takes one axis after the other, with a full step for each,
passes conservation, rotation in 1D and the embedding. The vortex catches it. Prototype: its finest
ratio falls to 3.25 or less for van Leer and 2.74 or less for MC, in both systems. A scheme that
skips an axis fails the embedding along that axis.

**No order is measured in 3D.** The leading error of taking the axes in turn is a sum over pairs of
axes, and each pair has the vortex in its plane: (x, y) and (y, z) bit for bit, (z, x) against its
exact averages. A run in 3D on the grids of ADR-20261215-2128, up to N = 256, would cost hours of
CPU time for each row, by the planner's guess.

## Rules that bite

- **Determinism (ADR-0005).** Existing runs keep their bits: one axis, one block and one thread run
  the operations of today. The hash's existing lines show it. `m4-exact-totals` is the one
  exception, and says so.
- **No allocation after init (ADR-0003),** on any thread. `alloc-guard` counts per thread. The test
  is the body that each thread runs, so it wraps each thread's own steps in
  `assert_no_allocations`, and `alloc-guard` and ADR-0014 stay as they are.
- **No `Mutex`, `RwLock`, `Arc` or `Cell`, no `thread::spawn`, no `unsafe`** (ADR-0014, ADR-0033,
  ADR-0039).
- **No defaults.** The blocks' cells and the number of threads are keys that every configuration
  spells out, so the tasks that add them edit every existing configuration. The hash does not cover
  a configuration.
- **`reference` uses arithmetic only,** and tolerances live only in `thresholds.rs`.

## Sessions

The three `m4-reference-*` tasks are references (ADR-0007): a session that claims one claims no
other task of this plan but a reference. The other tasks do not edit `crates/reference/`, with one
exception: `m4-shallow-combinations` lists finished rows in the table, and changes none of them.
It also raises the row counts that the tests there assert.

## Order

```
m3-reference-rows ── m4-reference-contract ── m4-reference-vortex ── m4-reference-rows
m4-morton-keys ── m4-block-tree ──┬── m4-block-exchange
                                  └── m4-team
m3-hydrostatic ── m4-shallow-hllc
m3-interface-review ── geometric-source-removal
tier-tag, m3-combinations ── ghost-nan-fill
m4-exact-sum, m3-example ── m4-exact-totals
ghost-nan-fill, m3-interface-review, m3-example, m4-reference-vortex ── m4-multi-axis
m4-multi-axis, m4-block-exchange, m4-exact-totals ── m4-blocks
m4-blocks, m4-team ── m4-threads
m4-threads, m4-shallow-hllc, m4-reference-rows ── m4-shallow-combinations ── m4-example
```

- Up to four lines run in parallel: the references, the mesh with the team, the exact sum, and
  shallow water's HLLC.
- **The solver tasks** run in series from `m4-multi-axis` on: they share the solver's files and the
  tests' configurations. `m4-exact-totals` can run beside `m4-multi-axis`, and does not wait for the
  interface review.
- **`ghost-nan-fill`** comes before `m4-multi-axis`, with which it shares `time_loop.rs`, so that it
  guards the new ghost fills from their first run. It follows `tier-tag` of the guardrails plan and
  precedes that plan's `floor-activation-count`, since all three edit the style guide and tidy's
  registry.
- **`m4-multi-axis`** does not wait for the last reference task, which covers only the new solver.

## Tasks

Acceptance tests are named `<crate>::<module or test file>::<test>`. Every PR needs the reviewer
app's approval; the table names what it needs beyond that.

| Task | Code owner's approval | Label |
|---|---|---|
| `ghost-nan-fill` | yes: `docs/TIGER_STYLE.md` | none |
| `geometric-source-removal` | yes: the ADR of `m3-interface-review` | probably `changes-tests`: it deletes a test |
| `m4-morton-keys` | yes: `crates/ndf/Cargo.toml` and `Cargo.lock` | none |
| `m4-exact-sum` | no | none |
| `m4-block-tree` | no | none |
| `m4-block-exchange` | no | none |
| `m4-team` | yes: ADR-0038, ADR-0039, `crates/mesh/Cargo.toml` and `Cargo.lock` | none |
| `m4-shallow-hllc` | no | none |
| `m4-reference-contract` | yes: `crates/reference/`, ADR-0007, ADR-0042, ADR-20261215-2128 | none |
| `m4-reference-vortex` | yes: `crates/reference/` | none |
| `m4-reference-rows` | yes: `crates/reference/` | none |
| `m4-exact-totals` | only with the label | `changes-results` if an existing hash line changes |
| `m4-multi-axis` | no | none |
| `m4-blocks` | no | none for results; perhaps `changes-tests` |
| `m4-threads` | no | none for results; perhaps `changes-tests` |
| `m4-shallow-combinations` | yes: `crates/reference/`, one list, and the row counts in the tests of `combinations.rs`, `shallow_water/tests.rs` and `multi_axis/tests.rs` | perhaps `changes-tests`; the results keep their bits |
| `m4-example` | no | none: new hash lines only (ADR-20261217-1026) |

A task that edits an existing test asks for `changes-tests` only if `cargo xtask test-integrity`
reports the edit.

### ghost-nan-fill

In builds with debug assertions, each stage sets every ghost cell of the state to NaN before it
fills any. A ghost cell that a fill leaves out then holds NaN, where today it holds the value of an
earlier stage, which is finite and wrong. The assertions on the state that follow stop the run. This
is what the style guide asks for under "Ghost cells and buffer bleeds".

- **Where:** in `Solver::stage`, before the loop over the faces. It writes the ghost cells only, and
  allocates nothing. Builds without debug assertions do not run it.
- **No result changes:** a correct fill writes every ghost cell again. The determinism hash shows
  it.
- **Its test,** in builds with debug assertions: a stage that leaves out the fill of one face stops
  at an assertion on the state. The stage before it filled that face, so without the NaN the run
  would go on. The test asserts on the message, so that an unrelated panic does not pass.
- **The style guide's rule** carries the tag `[planned:ghost-nan-fill]` once `tier-tag` is on
  `main`: its pull request, [#1297](https://github.com/namicfd/nami/pull/1297), adds the tag and its
  row in `PLANNED`, in `xtask/src/tidy/registry.rs`. This task removes the row, and replaces the tag
  with a sentence that names the step and its test. No tag takes its place: the guide's table has
  none for a unit test, and the code owner's ruling on #1297 adds none. The ratchet calls the
  removal an edit, which the reviewer app's approval settles.

`m4-blocks` keeps the step in front of the exchange between blocks.

### geometric-source-removal

The one follow-up of `m3-interface-review`, by points 8 and 11 of that task's ADR:
`Coordinates::geometric_source` goes, since nothing calls it, until M6 designs the interface that
curvilinear coordinates need. It changes no result.

- **The method goes** from the trait, from `Cartesian` and from the implementations in tests, in
  `coordinates.rs` and `update.rs`. So does its test, `cartesian_has_no_geometric_source`, which is
  why the PR probably needs `changes-tests`.
- **The documentation follows:** `coordinates.rs` no longer promises a geometric source. In
  `system.rs`, `FaceFrame` stops saying that every implementation uses `Direction`'s permutation of
  three components: shallow water has two. The traits' documentation, in `system.rs` and
  `source.rs`, states what point 3 of the ADR adds to it.
- **Its test,** `coordinates_need_only_areas_and_volumes`, is new: coordinates that implement
  `face_area` and `cell_volume` alone, with areas that differ, give the flux change and the source
  change computed by hand. It does not compile while the trait asks for `geometric_source`.
- **The ADR's list of frozen traits** loses the method's row, in the same PR, as its point 1 asks.
  The ADR is still a draft, on the branch `task/m3-interface-review`. If its path or its points
  change before it merges, this task follows the merged text.
- `crates/solver/src/problem.rs` mentions geometric source terms in one comment. `m4-multi-axis`
  owns that file and corrects it.

### m4-morton-keys

The key of ADR-0038 moves from `ndf::blocks` to `base::morton` (new), as the outputs plan asks, so
that `mesh` and `ndf` share it. `ndf::blocks` re-exports it, so no other crate changes, and its
tests stay where they are and still run on it. `ndf` gets its first dependency, `base`, which
`xtask/tests/crate_graph.rs` already allows.

The key's bits do not change: `ndf`'s fixture and the determinism hash show it.

### m4-exact-sum

`kernels::exact_sum` (new): the accumulator of "Totals". It has a function each to add a value, to
add another accumulator, to give and take its limbs, and to round to the nearest `f64`, ties to
even. It is `no_std`, of a fixed size, and asserts that each value is finite and that a named limit
of additions holds.

Tests compare it with sums that are known exactly: 1 + 2⁻¹⁰⁰⁰ − 1; the largest `f64` added and
taken away again; subnormal numbers; ties; and `sum_fixed` on integers. A sum beyond the range of
`f64` is asserted against, with a message.

### m4-block-tree

`mesh::tree` (new): the root grid of "Blocks", as a sorted array of keys. It gives a block's number,
its geometry, its neighbour across each face or the fact that the face is on the boundary, and the
contiguous range of blocks of each of n members, whose sizes differ by at most one. Everything is
allocated when the tree is made. A block may be its own neighbour across a periodic face.

It has no levels, no refinement and no table of 56 slots: M8 brings them, with the first use.

### m4-block-exchange

In `mesh::ghost`: the exchange of "Blocks" between the blocks of one pool, and a layer's copy into
and out of a plain slice, which `m4-threads` uses between pools. The copiers of `PeriodicFill` are
the template.

The test fills a domain with distinct values, cuts it into blocks, and compares every ghost cell,
edges and corners included, with the ghost cells of one block over the whole domain. It does so in
1D, 2D and 3D, with periodic and outflow boundaries, and with the blocks processed in a shuffled
order from a fixed seed (ADR-0038, Enforcement).

### m4-team

`mesh::team` (new): what "Threads" says the threads share, with no solver in it. `Team::run` takes
the number of members, the size of the buffers and the function that every member runs. A member has
its index and functions to wait, to agree on a maximum, on a failure and on a sum of limbs, and to
put a layer into a buffer and take it out.

- **The ADRs,** edited in place (ADR-20261222-1352):
  - by the answer to question 1, ADR-0039, point 2, says how ghost cells pass between threads, where
    it now says that the barrier orders phases over borrowed blocks. Point 2's bans stay;
  - by this plan's own proposal, ADR-0038's Enforcement says that each thread wraps its own steps in
    `assert_no_allocations`. That replaces its sentence that M4's plan amends ADR-0014: the counters
    stay per thread, so ADR-0014 stays as it is. The PR declares it under its Rule changes, and the
    code owner decides it by approving the PR.
- **Tests:** each function with 1, 2, 3 and 7 members; a panic in any member, in the first
  phase, in a middle one and in the last, ends the run with a panic and no hang; so do two panics
  in one phase; an error in the last phase reaches all; no member allocates after the first round.
- **One test forces the late look:** a member passes wait k − 1, another panics in the phase before
  wait k, and only then does the first look at the mark. The wait and the look are two functions
  inside the module, so that the test can put the panic between them. A protocol whose mark has no
  number always hangs in this test, and in a real run only now and then.
- `mesh` gets `alloc-guard` as a dev-dependency.
- A member blocked in a wait cannot end itself, so a wrong protocol shows as a test that hangs until
  the test runner's timeout. The PR says how the session saw each test end.

### m4-shallow-hllc

`kernels::shallow_water::hllc` (new): "HLLC for shallow water", as an inner solver of
`Hydrostatic`, over the same bounds on the fan as HLLE.

Tests: equal states give the physical flux; the depth's and the normal momentum's flux are HLLE's,
bitwise; a jump in v alone, at rest, has no transverse flux; the flux is mirror symmetric; a
supersonic face takes the flux of its upwind side.

### m4-reference-contract

`reference::multi_axis` (new): the contract of a run in a box, for Euler and for shallow water, and
the checks of the first list of "Checks". A problem has its cells along x, y and z, its Courant
number, its gas or gravity, its boundaries, and its initial averages with x fastest. The scheme
advances step by step, as in 1D. The 1D contracts do not change, and the checks they share are
written once.

- **The Courant limit** for d axes and its derivation (Several axes), as a function beside
  `courant_limit`, which the solver's tests compare with init's refusal.
- **The policy edits** of questions 2 and 3, in place, as the code owner decided:
  - ADR-0007's row on the convergence order names the polynomial vortex;
  - ADR-20261215-2128, point 6, gives the grids of the vortex in 2D, N = 32, 64 and 128;
  - ADR-0042, point 4, names the rotations that are bitwise, exactly these: every 1D problem along
    each axis, and a 2D problem from (x, y) to (y, z). It also says that the embedding check
    compares the steps of both runs, where it now says that the test fixes Δt.
- **Positive control,** independent of `kernels`: donor cell with Rusanov's flux, unsplit, with the
  hydrostatic step and the source for shallow water.
- **Negative controls:** a scheme that skips an axis fails the embedding; one whose step comes from
  the first axis alone fails the step rule; one that takes the x velocity as normal on every axis
  fails the rotation of a plane; one with the source along x alone fails the lake over a hill.

### m4-reference-vortex

The vortex, the oblique waves, their averages, the observed orders, the measured ceilings and their
anchor.

- **Self-tests:** the vortex satisfies the balance laws over a cell and a time interval, up to the
  quadrature's error; doubling the quadrature's nodes changes its averages by less than a
  thousandth of the smallest error that a control has.
- **Positive controls:** donor cell, and PLM with each limiter and integrator, with each of the
  systems' fluxes, all unsplit.
- **Negative controls:** PLM that takes the axes one after the other fails the order with van Leer
  and MC; γ or g wrong in the flux fails the ceilings.
- The error ceiling is also public on averages, for `m4-example`. So is a moved-correctly check of
  the 3D wave at N = 32, by the ratio that Euler's Riemann problems have,
  `EULER_MOVED_CORRECTLY_RATIO` = ½; a no-op, at ratio 1, fails it. Prototype: 0.014 for
  HLLE with van Leer, and 0.27 for a scheme that skips y or z. So this check does not show that
  every axis is updated. The embedding does.
- **If a row of the table in "Checks" falls below its bound** with the session's own control, the
  session stops and reports it. The profile or the end time must then change, not the bound.

### m4-reference-rows

Seven rows for shallow water with `hydrostatic HLLC`: donor cell with forward Euler, and PLM with
each limiter and each of SSP-RK2 and SSP-RK3. Their claims are those of the HLLE rows, with the
Courant limit derived for this flux: linearised, it is HLLE's for h and hu, and upwind for v. Each
gets its ceilings on M3's smooth problems and on the vortex, from its own controls. On the shear
wave the order-1 ceiling is derived with D = |u|.

**The rows are public and complete here, but not yet in `combinations::TABLE`.**
`the_canonical_set_covers_the_components_of_the_other_systems` in `xtask/src/determinism.rs` asks
for a canonical problem that runs each component of the table's shallow water rows, once
`m3-example` has given that system any problem. The solver cannot run this one before its row
exists. So `m4-shallow-combinations` adds the rows to the table together with the combinations and
that problem, and no check has to make an exception. The tests here run the seven rows by name.

### m4-exact-totals

`solver::diagnostics` takes the totals from `kernels::exact_sum`, for any number of blocks: the
exact sum of the cells, rounded once, times the cell volume.

**This is the one task that may change existing results.** The session first runs
`bazel test //:determinism`. If a line of `determinism.txt` changes, only the totals in the
`scalars` files may differ, which the session shows by comparing the runs' files. The PR then
raises `RESULTS_VERSION` by one, reports the totals before and after, and waits for the
maintainer's `changes-results`. If no line changes, it needs none of that.

### m4-multi-axis

Several active axes in the solver, on one block.

- **The step** of "Several axes". The solver holds a pool of fluxes, and one of sources, for each
  active axis, so a 1D run allocates what it does today.
- **Init** takes up to three active axes for Euler and two for shallow water. The number belongs to
  the system, beside the directions that `m3-combinations` adds. Advection and Burgers keep
  today's refusal, whose text no longer says "M0". Init refuses a Courant number above the limit
  for the active axes.
- **The profiles of the examples `euler` and `shallow` vary along one axis,** so the examples
  refuse several active axes themselves, with a configuration error that names the keys. Today they
  rely on init's refusal: `solver::euler` asserts that no second axis is active, so without this a
  configuration error would become a panic. `m4-example` adds the profiles that vary along several
  axes, and the others keep the refusal.
- The comment on `Combination::Coordinates` in `problem.rs` no longer names geometric source terms.
- `crates/solver/tests/multi_axis_reference.rs` (new): the contract over the solver, and every Euler
  and shallow water combination on the checks of its row.
- The PR reports the suite's time in CI. The planner's guess is 2 to 3 minutes of CPU time for
  Euler's vortex. If it binds, the lever is ADR-0042's split gate (point 6), not fewer
  combinations.

### m4-blocks

Many blocks in the solver, on one thread.

- Three keys, `mesh.block_cells_x`, `_y` and `_z`, with the refusals of "Blocks". They do not define
  the problem. A restart needs the blocks of its checkpoint, and refuses others by name. Every
  existing configuration gets them, with the domain's own cells, so existing runs keep one block.
- Every phase runs over all blocks. A stage sets the ghost cells of all blocks to NaN, in builds
  with debug assertions (`ghost-nan-fill`), then exchanges, then computes. Errors name the block
  and its cells in the domain.
- The buffers of `mesh::ghost::Exchange` come out of the run's memory budget ("Threads").
- Outputs, `cast` and restart write and read one record per block. `determinism.rs` reads them
  already: it hashes in the domain's order, whatever the blocks.
- `crates/solver/tests/decomposition.rs` (new): one problem in 1D, 2D and 3D gives the same bits for
  one block and for several shapes of block, with a source term, with outflow, and with the blocks
  processed in a shuffled order. A restart on many blocks continues bit for bit.

### m4-threads

The solver on `mesh::team`.

- The key `run.threads`, from 1 to the number of blocks. It does not define the problem, and a
  restart may use another number.
- Each member holds a `Solver` over its range of blocks. `Solver::init` with one thread keeps its
  signature, so the calls in existing tests stay, and only their configurations gain the key. The
  command line runs the team.
- The least step, the failure of any member, the totals and the outputs go through the team, as
  "Threads" says. Of several errors in one step, the lowest block's is reported.
- **The decomposition test** (ADR-0039, Enforcement): the problems of `decomposition.rs` with 1, 2
  and 3 threads, and one case with as many threads as blocks, give the same bits, outputs and
  totals included. A panic in one thread ends the command, with that thread's message.
- `docs/ARCHITECTURE.md` § 4(c), § 5.2 and § 7.4 are updated to match, here and not in the tasks
  before it, because `m3-interface-review` owns that file until `m4-multi-axis` starts.

### m4-shallow-combinations

- The seven combinations of `m4-reference-rows` in `COMBINATIONS`, each run against its row in 1D
  and 2D, and stepped without allocating. The names follow `m3-combinations`: the solver is
  `hydrostatic HLLC`. The example's module, `solver::shallow`, offers them too.
- **In the same PR,** the seven finished rows join `combinations::TABLE`, unchanged, and the
  determinism hash gets `shallow-hydrostatic-hllc-dam-break-x`, M3's dam break with a jump in v,
  with PLM MC and SSP-RK2 (`m4-reference-rows` says why). `every_m2_component_has_a_row`
  asserts the length of the whole table, so that number goes up by seven, and so does M3's count of
  the shallow water rows, if its test has one.
- **Two more test files of `reference` count the table's rows,** and their counts grow with it:
  - `shallow_water/tests.rs`: `every_shallow_water_row_holds_on_its_control` expects 14 rows;
  - `multi_axis/tests.rs`: `every_row_of_a_system_selects_the_checks_of_a_box` expects 35, and
    `every_vortex_control_passes_every_check_of_its_properties` expects as many shallow water rows
    as it runs controls with LLF and HLLE.

  The controls with HLLC exist, in tests of their own. The new counts change existing assertions,
  so the PR may need `changes-tests`.
- The rows and the counts go in a commit of their own, since `crates/reference/` is protected.

### m4-example

- The example `euler` gains the vortex in a plane and the oblique wave in 3D. The example `shallow`
  gains the vortex and the lake over a hill. Each spells out every key.
- Tests through `solver::cli::execute`, on several blocks and threads: each vortex meets its row's
  public ceiling; the lake stays at rest; and the 3D wave, at N = 32, passes the public
  moved-correctly check.
- **The determinism hash** gets three problems, each on several blocks and threads. Existing lines
  do not change:
  - `euler-vortex-xy`: PLM MC, HLLC, SSP-RK3, 16 blocks and 3 threads;
  - `euler-wave-xyz`: PLM van Leer, HLLE, SSP-RK2, 8 blocks and 2 threads;
  - `shallow-vortex-xy`: PLM minmod, hydrostatic HLLC, SSP-RK2, 4 blocks and 2 threads. It is not
    named after its solver, since only one problem may be.

## Part 2

Its plan will hold these, with what is known today:

- **The checks and backends of `math::sqrt`, `pow`, `min` and `max`,** and whether Euler's bounds on
  the fan keep their powers (M2's open question 1; ADR-0043). The layout prototype
  (`docs/research/layout-prototype.md`) has the numbers: with a copy of today's
  `math::sqrt`, depending on how it is inlined, nami's layout ran at 0.1 to 0.9 times Athena++'s
  speed, and at 1.8 to 1.9 times with a square root that
  vectorises and checks its argument in debug builds only.
  The options for one are the standard library's in `kernels`, a small audited `unsafe` wrapper, a
  patched `libm`, or to wait for `core::f64::math::sqrt`, still unstable on 1.100. Most need a
  policy decision, so the question goes to the code owner with part 2's measurements.
- **The face loops:** their release assertions and gathers per variable, which keep them scalar.
- **The comparison with Athena++** (ADR-0034, ADR-0039, point 7): the pinned build, the problem, the
  hardware, and how nami measures time, since `Instant::now` is banned in its crates.
- **The cost of the threads' exchange,** on blocks of the size that production uses.

## Sources

- **The balance of the vortex** and the error of Fromm's scheme on the oblique wave are derived
  above, and checked by the planner's prototypes. They rest on no published source.
- **Neal 2015** is cited as ADR-0039 cites it. The planner did not read it: `m4-exact-sum`'s session
  does.
- **Not checked:** what other codes use as Courant numbers, and how the standard library's `Barrier`
  allocates on systems other than Linux.

## Open questions for the code owner

All three are decided by the code owner, on 2026-12-25, in
<https://github.com/namicfd/nami/pull/1296#issuecomment-8061523605>. The same ruling adds
`ghost-nan-fill` and the removal of `Coordinates::geometric_source`. Each question keeps its options
and their reasons, and ends with the option that holds.

1. **How ghost cells pass between threads.** It decides `m4-team`, and through it `m4-threads`.
   ADR-0039, point 2, expects that scoped threads borrow disjoint ranges of blocks and that the
   barrier orders the phases. That covers each thread's own blocks, but not reading a neighbour's
   cells: the compiler does not know the barrier, and refuses.
   - (a) **Shared buffers of `AtomicU64`,** in one module. Pro: safe Rust; no ban is lifted, since
     atomics are not on the list; no allocation. M7's exchange between processes needs buffers too.
     Con: it is shared mutable state, which ADR-0033, point 5, avoids because it hides the flow of
     data; each layer is copied twice, at about a quarter of a plain copy's speed.
   - (b) **An `RwLock` around each block or buffer.** Pro: a neighbour's cells are read in place, or
     buffers are plain numbers. Con: ADR-0033's ban gets an exception, and a wrong phase shows as
     a lock that waits, perhaps for ever.
   - (c) **A small `unsafe` module** that hands out the cells of a phase. Pro: the fastest, with no
     copy. Con: a second place with `unsafe` (ADR-0014), and one that every result depends on.
   - (d) **New threads for each phase,** so that the borrows end with it. Pro: plain safe Rust. Con:
     it creates threads thousands of times and allocates each time, against ADR-0003 and ADR-0039.

   Decided: (a), as recommended. Part 2 measures its cost, and (c) stays possible behind the same
   functions if the cost matters.

2. **The grids and the vortex of the 2D references.** Two ADRs bear on it. ADR-20261215-2128, point
   6, says that every order-2 row runs its order and its ceiling on N = 64, 128 and 256. ADR-0007's
   table names the "isentropic vortex", whose usual form needs an exponential, which `reference`
   does not have. It decides `m4-reference-contract` and `m4-reference-vortex`.
   - (a) **N = 32, 64 and 128 along each axis, and the polynomial vortex,** with a sentence in each
     ADR. Pro: every row passes today's bounds there; about an eighth of the time of (b). Con: two
     rows with LLF have thin margins: shallow water's donor cell, 1.88 against 1.866, and Euler's
     minmod, 3.52 against 3.482.
   - (b) **N = 64, 128 and 256, and the polynomial vortex.** Pro: ADR-20261215-2128 as written, and
     more margin: LLF with minmod gives 3.74. Con: by the planner's guess, some 20 minutes of CPU
     time in each run of the suite for Euler alone.
   - (c) **(a) before merging, and (b) after it,** by ADR-0042's split gate. Pro: both. Con: the
     first use of that split for a reference, so more machinery.

   Decided: (a), as recommended. `m4-reference-contract` adds the two sentences.

3. **Which rotations are bitwise.** ADR-0042, point 4, asks for bitwise "rotation along x, y and z,
   by a cyclic permutation of the axes", and does not say whether the problem varies along one axis
   or several. ADR-0007 speaks of "a 1D problem rotated to y and z". With several active axes, the
   update adds one difference per axis in the order x, y, z. Rotating a 2D problem from (x, y) to
   (y, z) keeps that order, but to (z, x) reverses it, so the result differs by round-off. It
   decides one check in `m4-reference-contract`, and the update in `m4-multi-axis`.
   - (a) **Bitwise for every 1D problem along each axis, and for a 2D problem from (x, y) to
     (y, z),** recorded in ADR-0042. The vortex in (z, x) is held to its exact averages. Pro: the
     plain update. An error in the face frame of any axis still changes bits in the 1D checks. Con:
     a narrower check than the ADR's text can be read to ask for.
   - (b) **Add the differences of a cell in an order that no permutation changes,** smallest first,
     as |v|² does. Pro: every rotation is bitwise, in 3D too. Con: a sort of up to three numbers per
     variable and cell in the hottest loop, just before part 2 works on its speed.

   In both, the same edit of point 4 lets the embedding check compare the steps of the two runs,
   where the ADR says that the test fixes Δt. That is as strict: with other steps, the bits differ.

   Decided: (a), as recommended. `m4-reference-contract` names exactly these cases in ADR-0042,
   point 4.
