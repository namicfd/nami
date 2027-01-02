# nami architecture

> Status: **all seven topics discussed** between the maintainer and an agent (2026-11-26), and
> agreed except where the table says otherwise. Each section says whether it is agreed, proposed
> or open. The decisions themselves are
> ADRs in `docs/design/`, in force since they merged (ADR-20261129-1613). Where this file and an
> ADR disagree, the ADR wins.

| § | Topic | State | ADR |
|---|---|---|---|
| 1 | Purpose, users and success criteria | Agreed | [0034](design/0034-purpose-users-and-success-criteria.md) |
| 2 | Scope and roadmap | Agreed | [0035](design/0035-scope-and-roadmap.md) |
| 3 | Numerics | Agreed, except § 3.3 (proposed) | [0036](design/0036-numerics.md) |
| 4 | Core architecture | agreed; (a) confirmed by the layout prototype | [0043](design/0043-data-layout-and-kernel-shape.md), [0037](design/0037-extension-points-and-composition.md), [0038](design/0038-mesh-blocks-and-time-loop.md) |
| 5 | Performance and parallelism | Agreed (problem sizes open until M7) | [0039](design/0039-parallelism-and-communication.md), [0040](design/0040-infiniband-binding-crate.md) |
| 6 | Interface, output and determinism guarantees | Agreed | [0041](design/0041-interface-output-and-guarantees.md) |
| 7 | Verification strategy | Agreed | [0042](design/0042-verification-strategy.md) |

## 1. Purpose, users and success criteria

**nami is a production solver** for compressible magnetohydrodynamics and its sub-systems. It has
four goals:

- **Safety:** results you can trust. Rust's type system, TigerStyle assertions, bitwise
  determinism (ADR-0005) and references anchored outside the agent swarm (ADR-0007) make it so.
- **Speed:** at least as fast as Athena++ and AthenaK on the same problem and hardware.
- **Flexibility:** future features fit in naturally, through named extension points. The aim
  is to exceed AthenaK's feature set eventually.
- **A swarm-first demonstration:** agents write the code, and humans own the references, the
  thresholds and the ADRs. The project shows how far that approach goes.

**Users** are researchers, and agents working for them, who apply the code to study fluid
phenomena. The results are for the maintainer and a few former colleagues. There is no
public release and no promise of a stable interface yet.

**End state:** 3D classical MHD on static and adaptively refined grids. A stretch goal is
unstructured and moving grids, such as a moving Voronoi mesh. The feature set draws heavily on
existing codes, Athena++ and AthenaK first.

**Hardware.** nami is developed on a workstation, and production runs use several nodes
connected by InfiniBand. It targets CPUs only. GPUs are out of scope until a later ADR brings them
in.

**nami builds its own infrastructure.** The only runtime dependency is `libm` (ADR-0001), so there
is no MPI and no HDF5. That is deliberate: nami designs its own communication layer and output
format and tunes them to its needs. Reaching InfiniBand and similar fabrics takes a C system
library (libibverbs, libfabric or UCX). A small binding crate, with its `unsafe` confined to it as
`alloc-guard`'s is (ADR-0014), is acceptable for that. § 5 decides its shape in its own ADR.

### Failure

The project has failed if:

- **humans can no longer read the code;** or
- **its performance is significantly worse than Athena++/AthenaK.** The aim is to be faster.

### Success criteria

1. **Performance.** The measure is zone-cycles per second: cell updates per second, per core and
   per node. It is measured on the same CPUs and the same problem as Athena++ and AthenaK's
   CPU backend, with the same algorithm (for example PLM, HLLD, VL2 and constrained transport),
   each code built as its documentation recommends. The target is at least 1.0× per core and per
   node, and below 0.8× counts as failure. The scaling targets come with § 5.
2. **Correctness.** Every capability claim, such as "3D MHD on AMR works", is backed by
   references at every tier of ADR-0007. That includes the problems and published thresholds of
   Athena++'s regression suite, where they exist.
3. **Readability, with no human in the loop.** At each milestone, an agent session with no
   context reads a sampled module **without** its plan, and writes down what the module computes:
   its equations, its inputs, its assumptions. A second session compares that reconstruction with
   the plan. Each mismatch, and each place where the reader had to guess, becomes a finding, and
   each finding becomes a guardrail (ADR-0020). An agent reading agent-written code is a weaker
   test than a human reader. The maintainer reads code when they choose to, but nothing waits for
   it. TigerStyle's mechanical limits (function length, line length, naming, assertions) also
   apply.
4. **The swarm demonstration is recorded.** For each merged PR we record the cost, the
   maintainer's minutes, whether a human changed the code, and every defect that escaped and was
   found later.

### Tensions that later topics must resolve

- **Fast interconnects (§ 5).** With `std` alone, nami reaches other nodes only over TCP, whose
  latency is about ten times higher than RDMA's. The binding crate for InfiniBand amends
  ADR-0001 (it links a system library) and ADR-0014 (a second crate with `unsafe`, a second
  `#[expect(unsafe_code)]`, and the first `unsafe` in runtime code). § 5 writes
  that ADR, and also decides how the layer works over TCP and shared memory on the workstation.
- **Determinism costs speed.** ADR-0005 estimates 5–15% per step, and nami pays it against the
  performance target. In return, nami can offer results that are bitwise the same for any
  decomposition and thread count, if § 5 and § 6 choose to. That Athena++ does not offer this is
  background knowledge to verify before claiming it as a difference.
- **No allocation after init (ADR-0003) against AMR and moving meshes (§ 4).** Blocks and cells
  must come from fixed-capacity pools, sized at init from a configured memory budget.
- **Pencils against unstructured grids (§ 4).** ADR-0003's pencils cover structured blocks. A
  Voronoi mesh needs typed gathers as a first-class path, not as an exception.
- **Agents are users (§ 6).** Configuration, errors and output must be usable by an agent:
  explicit configuration, terse greppable errors, machine-readable diagnostics.

## 2. Scope and roadmap

### One data model from the first slice

1D is 3D with one cell in y and z, as in Athena++. The mesh is made of blocks from day one, and a
uniform grid is a single block. Coordinates are part of the model from the start: the update
uses face areas and cell volumes,

  ū ← ū − (Δt/V) (A_R F_R − A_L F_L) + Δt S_geom,

with non-uniform spacing allowed. Cartesian coordinates are the special case with constant areas
and volumes and no geometric source. So no milestone rewrites the data model, and every slice,
the first one included, exercises the real architecture.

### Flexibility through named extension points

Flexibility (§ 1) comes from a small, fixed set of extension points, not from a general framework.
They are:

- equation system and equation of state;
- Riemann solver and reconstruction;
- time integrator;
- coordinates;
- source terms;
- boundary conditions;
- refinement criteria;
- outputs.

Each is resolved at compile time, so hot loops have no `dyn` and no indirection (ADR-0003). The
run configuration picks one compiled combination once, at init. § 4 designs the interfaces. Two
risks: abstraction layers that make the code hard to read (§ 1, Failure), and compile time or
code size growing with the number of combinations. Keeping the set of extension points small and
fixed guards against both.

### Equation systems and physics

- **Equation systems, in order:** linear advection, Burgers, Euler, shallow water, ideal MHD.
  - Burgers and shallow water are not on the path to MHD. They exist to get the abstractions
    right, because an interface designed from one example is a guess.
  - The four systems before MHD differ in their number of variables (1, 1, 5 and 4 in the 3D
    data model, the bed of shallow water included), in nonlinearity, and in having source terms.
  - Shallow water includes bathymetry and is well-balanced (lake at rest), which tests the
    source-term interface the way a hydrostatic atmosphere will in Euler and MHD. Wet/dry fronts
    are deferred.
- **Core physics:** adiabatic and isothermal equations of state, passive scalars, and static
  gravity and user-defined source terms.
- **Next:** resistivity, viscosity and thermal conduction, explicit first and with
  super-time-stepping later.
- **Deferred:** self-gravity, the shearing box and cooling.
- **Deferred, but the architecture must not rule them out:** relativity, radiation and particles.
  The aim to exceed AthenaK (§ 1) includes them eventually.
- **Coordinates:** Cartesian, cylindrical and spherical.

### Milestones

Each milestone is a complete vertical slice, with references first (ADR-0007).

| M | Slice | Grid | What it adds |
|---|---|---|---|
| 0 | Linear advection: the walking skeleton | 1D, one block, Cartesian | The pipeline end to end: references, kernels, time loop, boundaries, output. It also exercises the task, claim and review process. |
| 1 | Burgers | 1D | Nonlinearity: a Riemann solution that is physical at a transonic rarefaction, shocks with known speeds |
| 2 | Euler | 1D | A system: equation of state, HLLE and HLLC, Toro's tests 1–5, Sod, Shu–Osher |
| 3 | Shallow water | 1D | Source terms and well-balancing. **Then a review of the equation-system interface** across all four systems, before it is frozen. |
| 4 | Euler and shallow water | 2D/3D, many blocks, threads | Unsplit multi-dimensional integration, block boundary exchange, the first performance comparison with Athena++ |
| 5 | Ideal MHD | 1D → 3D, constrained transport | HLLD, ∇·B = 0, Brio–Wu, linear waves, Orszag–Tang, field-loop advection |
| 6 | Curvilinear coordinates | cylindrical, spherical | Geometric source terms, CT on curvilinear grids |
| 7 | Multiple nodes | uniform grid | The communication layer: shared memory and TCP, then InfiniBand |
| 8 | Static mesh refinement | | Prolongation and restriction, flux correction, CT across refinement levels |
| 9 | Adaptive mesh refinement | | Refinement criteria, block pools, load balancing |
| 10 | Unstructured and moving (Voronoi) mesh, stretch goal | | Its own design pass first |

- Threads come at M4, because they decide the data layout.
- Curvilinear coordinates come before mesh refinement, so that prolongation, restriction and
  flux correction are written for every coordinate system from the start.
- Multiple nodes come before mesh refinement, because load balancing under AMR depends on the
  communication layer.

## 3. Numerics

### 3.1 Baseline: the standard methods, with Athena++ as the yardstick

nami implements the standard methods of the field. Athena++'s menu is the baseline, so that "the
same algorithm" in the performance criterion (§ 1) means the same thing in both codes. It is a
yardstick, not a design to copy (§ 3.3).

| Part | Baseline | Later (the interfaces allow it now) |
|---|---|---|
| Scheme | Method of lines: reconstruct, solve the Riemann problem, update, once per stage | |
| Time integrators | VL2 (van Leer predictor-corrector), SSP-RK2, SSP-RK3 | Higher-order and low-storage RK |
| Reconstruction | Donor cell; PLM with minmod, van Leer and MC limiters; PPM. Primitive variables by default, characteristic as an option. | WENO-Z; fourth-order finite volume (Felker & Stone 2018) |
| Riemann solvers | LLF and HLLE (every system); HLLC (Euler, shallow water); HLLD (MHD); exact for advection and Burgers | Roe |
| Constrained transport | Gardiner–Stone upwind CT, with face-centred magnetic field | |
| Source terms | Added unsplit in every stage; hydrostatic reconstruction for shallow water (Audusse et al. 2004) | |
| Diffusion | Explicit | RKL2 super-time-stepping (Meyer, Balsara & Aslam 2014) |
| Time step | Δt = C · min over cells and active directions a of Δxₐ / \|λₐ\|max, where C is the CFL number and \|λₐ\|max the largest signal speed along a. Only directions with more than one cell count. A minimum gives the same result in any order. | Per-level steps (§ 3.3) |
| Boundaries | Periodic, outflow, reflecting, user inflow; polar boundaries with M6 | Shearing box |

### 3.2 Positivity without silent floors

As far as we know, Athena++ keeps density and pressure positive with fixed floors that it applies
silently. That is background knowledge to verify before claiming it as a difference (ADR-0036).
nami may not apply floors silently (TIGER_STYLE.md, Physical admissibility). It uses named scheme
components instead:

1. **First-order flux correction**, as in AthenaK. Where a high-order update would make density
   or pressure non-physical, the affected faces fall back to the first-order flux. The update
   stays conservative and deterministic.
2. **A Zhang–Shu positivity limiter** for the higher-order schemes, used together with wave-speed
   estimates that are guaranteed upper bounds (Guermond & Popov 2016).
3. **Floors only as a last resort.** They are configured explicitly and every activation is
   counted per step. An unexpected count fails a test.

Each mechanism counts its activations and reports them per step.

### 3.3 Better than the baseline (proposed)

**Firm goals:**

- **Every selectable combination is verified.** Each combination of equation system,
  reconstruction, Riemann solver, integrator and coordinates that the configuration can select
  passes the reference tiers of ADR-0007. With compile-time extension points (§ 2), the selectable
  set and the tested set are the same set.
- **Provable positivity** (§ 3.2).
- **Well-balanced gravity** for hydrostatic equilibria in Euler and MHD, extending the shallow-water
  well-balancing of M3.

**The interfaces must allow these now; they are built later:**

- **Subcycling in time per refinement level** (M9). Each level takes its own Δt, and fluxes and
  electric fields are corrected between levels. The time-integration and flux-correction
  interfaces must not assume one global Δt.
- **Higher order:** WENO-Z and fourth-order finite volume. The ghost-cell width comes from the
  reconstruction, as a compile-time constant. Cell averages and point values are distinct types,
  so a fourth-order scheme cannot mix them up.

### 3.4 What this means for § 4

- Reconstruction works on primitive variables, so converting between conserved and primitive
  variables is part of the equation-system interface. For relativity, that conversion needs a
  root finder with a named iteration limit and an assertion that it converged (TIGER_STYLE.md).
- VL2 with constrained transport needs fluxes on faces and electric fields on edges. The edge
  terms go beyond ADR-0003's access forms. It is the CT exception that ADR-0003 already foresees.
  ADR-0043 leaves it to M5's plan, which writes its ADR.
- Positivity mechanisms work per face and per cell, and count their activations. They need an
  output channel for the counts that does not allocate.

## 4. Core architecture

The topic has three parts:

- (a) data layout and kernel shape;
- (b) the extension-point interfaces and how they compose;
- (c) the mesh and blocks, and what happens at init versus in the time loop.

### 4(a) Data layout and kernel shape (agreed, confirmed by the prototype)

- **Structure of arrays.** A block stores one array per variable, laid out `[var][k][j][i]` with
  i fastest, as Athena++ and AthenaK do.
- **Kernels work on row stencils.** The loop over i vectorises in every sweep direction. A sweep
  in y reconstructs from the rows at j−1, j and j+1 (and further for wider stencils), each
  contiguous in i, so nothing is transposed or copied into pencils. Vectorising across i does not
  reorder any floating-point operation, so it is compatible with ADR-0005.
- **Per-face physics over named-field state structs,** for example
  `EulerPrimitive { density, velocity: [f64; 3], pressure }`. Riemann solvers and equations of
  state are written for one face and called in a loop over i that loads each field from its own
  row.
  - On stable Rust, an associated constant cannot be an array length in generic code, so state
    types are associated types in any case.
  - Named fields also read better than `[f64; NVAR]` with constant indices (§ 1, readability).
- **This amends ADR-0003:**
  - pencils become row stencils;
  - `[f64; NVAR]` becomes named state structs;
  - typed gathers stay;
  - raw indexing stays banned.

  ADR-0043 records it.
- **The prototype** (`docs/research/layout-prototype.md`) measured 3D Euler (PLM, HLLC, SSP-RK2,
  one core):
  - structure of arrays with row stencils ran at 1.9× Athena++'s fastest build at 64³ and 1.86×
    at 128³, with `f64::sqrt` (banned today) and `debug_assert!` in `math::sqrt`; with today's
    `math::sqrt` it fails the target (below);
  - array of structures and the hybrid reached 1.1–1.2×;
  - every layout gave bitwise-identical output, with Athena++'s L1 error to seven digits;
  - block sizes known at compile time changed neither the code nor the speed.

  It also found that a copy of `kernels::math::sqrt` as written today (libm's legacy-SSE `sqrtsd`,
  with an `assert!` on every call) drops nami to 0.1× of Athena++ (below the 0.8× failure line)
  or 0.9× (below the 1.0× target), depending on inlining. The decision on
  `sqrt` is deferred to M4 (the M2 plan, open question 1).

### 4(b) Extension points and how they compose (agreed)

**A run is a compiled combination.** A user writes a small **problem crate** that depends on nami.
It provides the initial conditions, user boundary conditions and source terms, and names its
combination of extension points in Rust types. The runtime configuration sets only parameters
(resolution, CFL number, γ, end time, outputs), and init validates them and returns a `Result`.

- The speed comes from monomorphisation: the Riemann solver, the equation of state and the
  reconstruction are inlined into the row loop, constants fold, and the loop vectorises.
  Selecting among already-compiled combinations once at init would be just as fast. Compile-time
  selection wins in two other ways:
  - build cost: each build compiles only what it uses;
  - more constants: block size, the number of passive scalars and the ghost width can be
    compile-time constants, and loops of known length can be faster. Whether block size should
    be one is for the prototype to measure.
- A problem crate may compile several combinations and select one at init.
- nami's own test suite instantiates every supported combination, which is how "every selectable
  combination is verified" (§ 3.3) is achieved.

**Four systems use these interfaces,** and
[ADR-20261225-0807](design/20261225-0807-equation-system-interface.md) reviewed them. It lists the
frozen traits of the equation-system point and what every system must do. A pull request that
changes one of them edits that ADR. One test, `crates/kernels/tests/equation_systems.rs`, runs the
same checks on every system.

**The extension points:**

- **Equation system.** A trait with associated types `Conserved` and `Primitive` (named-field
  structs, § 4(a)) and `Parameters`, such as γ, always spelled out with no `Default`. It provides:
  - conversion between conserved and primitive variables;
  - the physical flux along a face normal;
  - the largest signal speed, a guaranteed upper bound that is asserted.

  A variable that is constant in time, such as the bed of shallow water, is a variable of the
  conserved state with zero flux.
- **Admissible states.** A small trait, implemented per system: which states are physical, such as
  those of positive density, and which variable makes a state inadmissible. The solver never changes
  such a state, and stops when a step or a stage is about to read it. No check sees the state that a
  run ends with.
- **Wave-speed bounds.** A small trait, implemented per system: the smallest and largest signal
  speeds of the Riemann fan, given the left and right states. These are guaranteed bounds
  (§ 3.2). It also gives the range of one state's signal speeds, which the solvers check the bounds
  against.
- **The face frame.** Riemann solvers only see states rotated into the face's frame, normal
  component first.
  - On structured grids the rotation is an exact permutation: it decides which row is loaded as
    the normal velocity, and costs nothing. The transverse components follow in cyclic order
    (for an x face y, z; for a y face z, x; for a z face x, y), so a problem rotated by a cyclic
    permutation of the axes gives the same bits (§ 7.4). Shallow water has two components, x and
    y, and no z face.
  - Unstructured grids add a general rotation later. Every Riemann solver works there unchanged,
    but those results are not bitwise rotation-invariant.
  - For MHD, the face fills the normal magnetic field from the face-centred field; it is not
    reconstructed.
- **Riemann solvers.** A trait `RiemannSolver<E>`.
  - LLF and HLLE are implemented once, for every system with wave-speed bounds.
  - HLLC (Euler, shallow water) and HLLD (MHD) are implemented per system.
  - The compiler rejects a combination that does not exist.
- **Reconstruction.** Works per variable over rows, so it does not depend on the equation system.
  Characteristic reconstruction asks the system for its eigenvectors through a separate trait.
  The ghost width is a constant of the reconstruction type.
- **Time integrators as data.** Each integrator is a constant table of stages in the low-storage
  3S* form (Ketcheson 2010): a few coefficients per stage, two or three registers allocated at
  init, and the reconstruction order of each stage. One generic driver runs the table. The form
  covers forward Euler, SSP-RK2 and SSP-RK3, RK4, SSP-RK(5,4) and VL2, whose first stage is donor
  cell with half a step. Implicit-explicit methods and super-time-stepping get their own drivers
  when they come.
- **Coordinates.** A trait for face areas and cell volumes. Curvilinear coordinates also have
  geometric source terms, whose interface M6 designs. The Cartesian version returns constants, which
  fold away, and its update is written per direction as (Δt/Δxₐ) times the flux difference, because
  the compiler does not fold A/V into 1/Δx and the two round differently (§ 7.4). The curvilinear
  versions read arrays precomputed per block at init.
- **Source terms.** Added in every stage, after the fluxes.
  - `SourceTerm` is for a source that balances a flux difference, as that of the bed does. It is
    called once per cell and sweep, with the states at the cell's two faces, and gives the source in
    units of a flux difference.
  - A source given as a density, such as friction or a user's source, needs the cell's own state,
    its position or the time, and acts once per cell. It gets a trait of its own with the first plan
    that has one.
  - Several sources compose statically as a tuple, applied in a fixed order. That comes with the
    second one.
- **Boundary conditions.** Chosen per block face at init, and dispatched once per face per stage
  with a `match`, never per cell. User boundary conditions come from the problem crate.

**How this list maps onto § 2's.** Wave-speed bounds, admissible states and the eigenvector trait are parts of the
equation-system point, split into small traits, not new extension points. The equation of state
belongs to the equation system: M2's γ-law lives in Euler's parameters, and a trait of its own
comes with the second adiabatic one (the M2 plan, open question 2). Refinement criteria stay an
extension point whose interface comes later, with M9 (ADR-0037). The interface of user-defined
outputs is the trait `solver::output::FieldOutput`, which a problem composes with
`Problem::own_outputs` ([ADR-20261222-2149](decisions/20261222-2149-outputs-interface.md)); § 6
fixes the output format.

### 4(c) Mesh, blocks, and init versus the time loop (agreed)

**Blocks.**

- Every block has the same size: nx1×nx2×nx3 cells plus ghost cells. That gives one scratch size,
  equal work per block, and refinement that splits a block into 8 children of the same size.
  Block size may become a compile-time constant (§ 4(b)) if the prototype shows that it helps.
- A block's state is its slice of a pool, in the layout of § 4(a). For constrained transport, a
  block also holds the face-centred magnetic field and the edge electric fields, each with one
  extra cell in its staggered direction.
- A uniform Cartesian block stores only its origin and spacing. Curvilinear and non-uniform blocks
  store their face positions, areas and volumes, computed at init.

**The block tree is a linear octree.**

- It is a sorted array of Morton keys, as typed newtypes (ADR-0002). A key is a `u64`: the
  interleaved logical coordinates of the block's lowest corner at the finest level, 19 bits per
  direction, above a 5-bit level field. So the root grid's blocks per direction times
  2^(maximum level) must be at most 2¹⁹, which init checks (ADR-0038).
- Finding a neighbour is arithmetic on the key followed by a binary search: iterative, with fixed
  bounds, and no recursion (ADR-0006).
- The Morton order is also the space-filling curve that load balancing partitions, so the
  partition is deterministic.
- With 2:1 balance between levels, a 3D block has at most 56 neighbour slots: up to 4 per face,
  2 per edge and 1 per corner. Every neighbour table is a fixed-size array.

**Pools with a fixed capacity.**

- The configuration sets a memory budget. Init turns it into a maximum number of blocks per rank,
  and allocates every pool once: block storage, neighbour buffers, flux-correction buffers, and
  scratch space for each thread.
- Refining takes slots from a fixed free list, and coarsening returns them.
- Running out of slots is an operating error. The run stops cleanly, writes a checkpoint, and
  reports the memory it would have needed. It never allocates (ADR-0003).

**Init.** `Solver::init(config, problem) -> Result<Solver, InitError>`:

1. validates the configuration;
2. builds the initial tree, refining iteratively up to a configured maximum level;
3. allocates every pool;
4. calls the problem's initial conditions.

Nothing after init allocates. Runtime code does not link `alloc-guard` (ADR-0014), so tests prove
this by running the steps after init inside `assert_no_allocations`. Its counters are per thread
today, so once the thread pool exists (M4) the test must count allocations on every thread, which
amends ADR-0014 (ADR-0038).

**One step** runs the integrator's table of stages (§ 4(b)). Every stage runs a fixed list of
phases over all blocks:

1. fill ghost cells, and exchange them between blocks and ranks;
2. compute the fluxes for each direction with the row kernels;
3. compute the edge electric fields (constrained transport);
4. update;
5. add the source terms;
6. apply the positivity correction (§ 3.2);
7. correct fluxes and electric fields between refinement levels.

After the last stage, the next time step is the minimum over all blocks, which does not depend
on order. AMR regrids every N steps: tag blocks, refine and coarsen within the pool, rebalance
(§ 5).

**Bulk-synchronous first.** Each phase finishes on every block before the next one starts. The
overlap of communication with computation (interiors first, then the cells next to boundaries)
comes in M7, without changing any kernel. Block order never changes results: a block's update
depends only on its own data and its ghost cells, the time step is a minimum, and diagnostic sums
use the exact accumulator of § 5.4.

**Crates.**

- A new `mesh` crate holds the tree, the neighbour tables and the pools.
- `kernels` never sees the mesh, so the face-frame physics of § 4(b) can be reused on unstructured
  meshes later.
- The manifest change lands in M0 as its own protected commit.
- An unstructured or Voronoi mesh (M10) will be a second mesh kind with its own design pass. It
  shares `kernels`, not `mesh`.

## 5. Performance and parallelism

The hardware is fixed in § 1: CPUs only, a workstation for development, and production on several
nodes connected by InfiniBand, scheduled by Slurm.

### 5.1 Within a core: auto-vectorisation only

Explicit SIMD needs `std::arch` intrinsics, which are `unsafe`, or `std::simd`, which is
nightly-only. So the row kernels of § 4(a) must vectorise on their own, which the layout prototype
measures. A loop that does not vectorise is restructured, never rewritten with intrinsics.

### 5.2 Within a node: one process per NUMA domain, with threads

- Threads are created once at init with `std::thread::scope` and live for the whole run.
- Blocks are assigned to threads statically, in contiguous ranges along the Morton curve. There is
  no work stealing, so the schedule is the same every run.
- Phases are synchronised with `std::sync::Barrier`.
- Each thread writes its own blocks first at init, so their memory pages land on its NUMA node.
- Threads share ghost cells within a process without passing messages. Scoped threads borrow
  disjoint ranges of blocks, so there is no `std::thread::spawn`, `Arc` or `Mutex` (ADR-0033
  point 5 bans them, and ADR-0039 is the threads ADR it asks for).

### 5.3 Between nodes: nami's own communication layer

- **A `Transport` trait** has three implementations:
  - in-process: several ranks in one process, for deterministic tests on the workstation;
  - TCP, over `std::net`;
  - InfiniBand verbs, through the binding crate of ADR-0040.
- **No new message pattern after init.** Every pair of neighbouring ranks gets a persistent channel.
  Its buffers are sized at init from the memory budget, like the block pools (§ 4(c)). When AMR
  rebalances, channels and buffer space are reassigned within that capacity, never allocated. A
  rebalance that needs more is an operating error, like running out of pool slots.
- **Collectives:** a barrier, a minimum (for the time step), sums for diagnostics, and an all-gather
  of tree changes under AMR.
- **Launching:** Slurm's `srun` starts the processes, and each reads its rank from `SLURM_PROCID`
  and the number of ranks from `SLURM_NTASKS`. Rank 0 runs a rendezvous over TCP, where the ranks
  exchange their addresses, including their InfiniBand queue-pair information. nami has no
  launcher of its own.
- **A failed link is an operating error.** The run stops and writes a checkpoint if it can.

### 5.4 Bitwise-identical results for any decomposition

One thread or a thousand ranks, any placement of blocks: the result is bitwise the same. This
extends ADR-0005.

- A block's update depends only on its own data and its ghost cells, and the ghost cells hold the
  same values whatever the layout.
- The time step is a minimum, which does not depend on order.
- Diagnostic sums, such as conservation totals, use an exact accumulator (an integer
  superaccumulator) whose result does not depend on order. Across ranks it replaces
  `sum_compensated`. It is not in the hot path.
- Refinement decisions depend only on block data. Load balancing changes where blocks live, not
  what they compute.

So every scaling run is also a correctness test.

### 5.5 Targets and measurement

- **Per core and per node:** at least 1.0× Athena++ on the same CPUs and the same algorithm, and
  below 0.8× counts as failure (§ 1).
- **Scaling, first target:** at least 90% weak-scaling efficiency from 1 to 64 nodes. Problem sizes
  and strong-scaling targets are set with M7.
- **Measurement:**
  - Gungraun instruction counts in CI catch regressions;
  - zone-cycles per second against Athena++ on the workstation at every milestone, not in CI,
    because shared runners are too noisy;
  - scaling runs on the cluster from M7 on.
- **Widths:** Morton keys and global cell numbers are `u64`. A key uses 62 bits: 3 × 19 bits of
  coordinates and 5 bits of level (§ 4(c), ADR-0038). ADR-0002's limit of 2³² − 1 cells per rank
  stays.

## 6. Interface, output and determinism guarantees

nami follows no outside standard for its interface or files. It optimises for its own goals.
Compatibility with existing tools is welcome where it comes for free. nami has its own viewer
(ADR-20261217-0004).

### 6.1 Running a problem

A problem crate (§ 4(b)) is a small binary whose `main` calls `nami::run::<Problem>()`. Its
commands are:

- `run <config>`;
- `check <config>`: validates without running, for agents and for job scripts;
- `restart <checkpoint>`, where the checkpoint is the path of a `.ndf` directory.

`--set key=value` overrides one value of the configuration.

### 6.2 Configuration

The configuration is a strict subset of TOML, read by nami's own parser (ADR-0001 rules out a
crate).

- There are no defaults. Every key the compiled combination needs must be present (TIGER_STYLE.md:
  numerical configuration is spelled out in full).
- Unknown keys, missing keys and wrong types are errors. The message names the file, the line and
  the fix.
- The resolved configuration is written into every `.ndf` output.

### 6.3 Scalars and errors

- Global scalars every n steps go to a JSON Lines file, as an output of the kind `scalars`
  (ADR-20261217-0001): time, time step, conservation totals, and the activation counts of
  positivity mechanisms and floors (§ 3.2).
- Errors on stderr are one line each and start with `ERROR`.
- The buffers for both are allocated at init.

### 6.4 Outputs

- **Everything a run writes is a named output of one kind** (ADR-20261217-0001):
  - `checkpoint`: the full state in `f64`, which a run restarts from and the viewer reads;
  - reductions of the state, cheaper and written more often: `cast` first, then slices and
    projections;
  - `scalars` (§ 6.3).
- **nami's own container, `.ndf`.** Each output time of a checkpoint or a reduction is a
  directory, `<run>/<name>/NNNNNN.ndf/`, holding a text index, the resolved configuration, a
  block table and raw little-endian data files, one per node (ADR-20261217-0003). Every writer
  writes its blocks at offsets computed in advance, with `pwrite`, which gives parallel I/O
  without MPI-IO. There are no ghost cells.
- **The index records the problem's definition,** the mesh and every variable's name and
  centring. Readers ignore unknown content unless `[requires]` names it.
- **Checkpoints keep exact bits.** A restart may use any number of threads and ranks.
- **Readers:** the crate `ndf`, used by the solver and the viewer; a small Python reader in
  `tools/` that needs only numpy. An XDMF sidecar that lets ParaView and VisIt read the raw data
  is optional, kept only if it stays free.

### 6.5 Version metadata

Every `.ndf` output records:

- the format's major and minor version: a reader refuses another major version;
- `results_version`: an integer in the code that goes up by one when a PR changes an existing
  hash line in `crates/solver/determinism.txt`; a new problem's line does not bump it
  (ADR-20261217-0324). Two outputs with the same `results_version` and configuration are
  expected to be bitwise equal for the problems that an existing hash line covers; a change
  that moves bits only on a path no such problem runs keeps `results_version`;
- the build:
  - the nami commit, flagged if the working tree was dirty;
  - the `rustc` version;
  - a hash of `Cargo.lock`;
  - the target and its CPU flags;
  - the type names of the compiled combination;
- the resolved configuration.

A build script that uses only `std` gathers the build fields at compile time. On restart, nami
refuses a checkpoint of another major version of the format, always. It then compares the
checkpoint with the running build. If any of the fields that affect bits differ
(`results_version`, the `rustc` version, the `Cargo.lock` hash or the compiled combination),
the restart is refused and the message names the difference. The commit, the dirty flag and
the target are recorded but do not refuse a restart, since § 6.6 promises the same bits across
them. `--allow-different-build` overrides the refusal for a different build, and the output
then records that the restart guarantee does not hold.

### 6.6 Guarantees users can rely on

With the same source, `Cargo.lock`, toolchain and configuration, a run is bitwise reproducible
(a determinism hash covers the data, not the index, whose commit changes every time):

1. across platforms: Linux on x86_64 and on aarch64 (ADR-0005);
2. across decompositions: threads, ranks and the placement of blocks (ADR-0039);
3. across restarts: a run that stops and restarts from a checkpoint gives the same bits as one
   that does not stop.

Bits are **not** guaranteed to match across `results_version` changes, which include toolchain
upgrades. Each such change is labelled `changes-results` and explained (ADR-0005).

There are no Python bindings: `pyo3` is a crate, so ADR-0001 rules it out. Python only reads
output.

## 7. Verification strategy

ADR-0007 sets the rules: references live in a code-owned crate, land before the feature, are
anchored outside the swarm, and are sorted into tiers. This section scales those rules to many
combinations, multi-D, AMR and ranks.

### 7.1 Check suites are chosen by declared properties

- `reference` defines one contract per equation system: a scheme is something that runs a
  problem and returns cell averages.
- Each supported combination has one row in a table in `reference`, which names it and declares
  its properties (formal order, TVD, positivity-preserving, well-balanced, divergence-free).
- `reference` maps the declared properties to the checks they imply; divergence-free maps to
  ADR-0007's ∇·B invariant. The test that instantiates every combination fails for one without
  a row. So the implementer cannot pick checks, and a change to what a combination claims is a
  change to `reference`, which the maintainer approves. That review, not a mechanism, catches a
  combination that claims too little. This is how every selectable combination gets verified
  (§ 3.3, ADR-0036).

### 7.2 An outside anchor for every system

| System | Anchor |
|---|---|
| Advection | Exact solution |
| Burgers | Exact Riemann solution; Rankine–Hugoniot shock speeds |
| Euler | Toro's published star states for tests 1–5 (ADR-0007) |
| Shallow water | Exact dam-break solution; lake at rest preserved to a few ULP a step, with the threshold in `reference` (ADR-0007); for its source term, the exact steady flow over a bump and the exact wave on a uniform slope |
| MHD | Published Ryu–Jones Riemann problems; linear waves with analytic eigenvectors, against Athena++'s published error thresholds |
| Other source terms, curvilinear coordinates, diffusion | Manufactured solutions generated with SymPy (ADR-0007) |

### 7.3 Reference data from PyClaw and from Athena++

Pinned Athena++ is built anyway for benchmarking (ADR-0034), and it is an independent
implementation. For MHD and constrained transport (Orszag–Tang, rotor, field loop, MHD blast) it
is a better source of reference data than PyClaw. Its data is committed with a provenance file
(tool version, commit, input, command, date), and only a PR the maintainer approves may
regenerate it, as for PyClaw.

### 7.4 Bitwise tests that come with the architecture

- **1D embedded in 3D:** a 1D problem on a Cartesian 3D grid that is uniform in y and z gives
  exactly the 1D bits, because the transverse flux differences are exactly zero. Two conditions
  make this hold:
  - both runs use the same Δt. The 3D CFL condition also sees the transverse directions, which
    can bind, so the test fixes Δt;
  - the Cartesian update is written per direction as (Δt/Δxₐ) times the flux difference, not as
    face areas over a volume, so it reduces exactly to the 1D form (§ 4(b), Coordinates).

  That covers cell-centred schemes. With constrained transport (M5), By and Bz are updated from
  corner electric fields that average face fields, and that average does not round to the 1D
  field even for y-uniform data.
- **Rotation:** the same problem along x, y and z, rotated by a cyclic permutation of the axes,
  gives identical bits for cell-centred schemes. The face frame is an exact permutation with the
  transverse components in cyclic order (§ 4(b)), and cell-level norms such as |v|² and |B|² add
  their squared components in an order that no permutation changes, such as smallest first.
  Without that, `(u²+v²)+w²` and `(w²+u²)+v²` round differently. Shallow water is rotated
  between x and y only, since z is its vertical.
- **Constrained transport** is left out of these two tests until M5's plan shows how they hold.
  Writing the corner formula as the 1D field plus terms that are exactly zero needs data uniform
  in y and z, and a Riemann solver whose electric field for equal left and right states is
  bitwise the cell-centred one, which HLL's and HLLD's are not (a Roe- or LLF-type flux is).
  For rotation, constrained transport adds to the conditions above only that the corner sums
  are written in cyclic axis order (Ez: x then y, Ex: y then z, Ey: z then x). That does not
  depend on the Riemann solver, so an HLL or HLLD scheme can meet it. ADR-0007 asks for the
  rotation test to be bitwise, so M5's plan either makes it hold for constrained transport or
  proposes an amendment.
- **Full refinement:** a mesh refined everywhere to level L gives the bits of a uniform mesh at
  level L.
- **Decomposition and restart** (§ 5.4, § 6.6).
- **Conservation across refinement levels** to round-off, measured with the exact accumulator.

### 7.5 Benchmark problems as regression tests

They are compared through norms and probe values against their reference data:

- **Hydrodynamics:** Sod, Shu–Osher, Woodward–Colella blast, double Mach reflection,
  Kelvin–Helmholtz, and the polynomial vortex for convergence.
- **MHD:** Brio–Wu, Orszag–Tang, rotor, MHD blast, field loop, oblique linear waves in 3D.

### 7.6 The split gate

- **Before merging** (ADR-0009's budget of about five minutes): a fixed, deterministic sample of
  combinations at coarse resolution.
- **After merging:** the full matrix, and mutation testing of the solver code against the
  references, with automatic revert on failure (ADR-0009).

### 7.7 Thresholds are Rust constants

Thresholds live in `crates/reference/src/thresholds.rs`, not in `thresholds.toml`. Each one is a
typed constant whose doc comment derives its value, and the file is as code-owned as any other
reference. There is no parser on the trust path: the configuration parser of § 6.2 belongs to the
solver, and the references do not depend on the code they check.
