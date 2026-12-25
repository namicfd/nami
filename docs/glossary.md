# Glossary

The one meaning of each word in nami's numerical code and documents that could be overloaded
(`TIGER_STYLE.md`, Naming). Each definition is taken from the source it cites. Where this file and
an ADR disagree, the ADR wins, and this file is wrong.

An entry is a heading `## <term>` with the definition below it. The entries are in alphabetical
order, and each term has one.

## active axis

An axis of a block with more than one interior cell. An axis with one interior cell is inactive: no
stencil reads across it, and it has no ghost cells. (`crates/mesh/src/block.rs`)

## backstop

An `assert!` once per row after a kernel's or a face loop, active in every build. It backs the
`debug_assert!`s on each cell or face, which `release` leaves out. The solver's check of the state
is another thing, the "per-block backstop". (ADR-0004, ADR-20261215-1518)

## block

The unit that the mesh is made of: a box of cells with its ghost cells. Every block of a run has
the same size, and a uniform grid is a single block. (ADR-0035, ADR-0038)

## block face

One of the six sides of a block, where a boundary condition applies. The type is
`mesh::ghost::Face`. Plain "face" is a face of a cell. (ADR-0037, `crates/mesh/src/ghost.rs`)

## cell average

The mean of a variable over a cell, which the update advances. It is not a point value: the two are
to be distinct types. (ADR-0036, point 4)

## checkpoint

The kind of output that holds the full state in `f64`, from which a run restarts.
(ADR-20261217-0001, point 1)

## combination

The choice of extension points that a run is compiled with, named as Rust types. The configuration
picks one compiled combination at init, and a boundary condition among those that the combination
allows, which so far every block face takes. (ADR-0037, point 1, `crates/solver/src/problem.rs`,
`crates/solver/src/time_loop.rs`)

## Courant number

The factor C in the time step Δt = C · min Δxₐ / |λₐ|max, with the minimum over the cells and the
active axes a, and |λₐ|max the largest signal speed along a. With one active axis of uniform
spacing that is ν Δx / s, as the code writes it, with s the largest signal speed of any cell. The
style guide and `docs/ARCHITECTURE.md` also call it the CFL number. (ADR-0036, point 1,
`crates/solver/src/time_loop.rs`)

## direction

The axis that a face normal points along, and so the axis of a sweep.
(`crates/kernels/src/system.rs`)

## extension point

One of the fixed set of places where nami takes different implementations, resolved at compile
time, such as the Riemann solver or the coordinates. Adding one needs an ADR; adding an
implementation of one does not. (ADR-0035, point 2, ADR-0037)

## face

The surface between two neighbouring cells, where the flux is computed. A side of a block is a
"block face". (ADR-0035, ADR-0037)

## face frame

The frame in which a Riemann solver sees its states: the normal component of a vector first, then
the transverse components in cyclic order. (ADR-0037, point 3)

## floor

A lower bound that a scheme forces on a value, such as the density. nami has no silent floors: one
is a named part of the scheme, configured explicitly, and counts its activations. (ADR-0036,
point 2, `TIGER_STYLE.md`, Physical admissibility)

## flux

The numerical flux at a face, which a Riemann solver returns and the update takes differences of.
There is exactly one per face, shared by its two cells. The flux function of the equations is the
"physical flux". (`TIGER_STYLE.md`, Naming, and Conservation and form)

## ghost cell

A cell of a block outside its interior, which holds a copy of a neighbour's cell or a value set by
a boundary condition. It is written before it is read, every step. (ADR-0038, `TIGER_STYLE.md`,
Ghost cells and buffer bleeds)

## ghost layer

The ghost cells at one distance from the interior: a layer is one cell thick. The number of layers
on a side is the ghost width. (`TIGER_STYLE.md`, Assertions, `GHOST_LAYERS`)

## ghost width

The number of ghost cells on each side of the interior along an active axis. It is a compile-time
constant of the reconstruction, `GHOST_WIDTH`. (ADR-0037, point 2,
`crates/kernels/src/reconstruct.rs`)

## init

The part of a run before its first step: validating the configuration, allocating all memory and
setting the initial conditions, or the state of the checkpoint that a restart reads. Nothing
allocates after it. It is `Solver::init`, and in a problem binary `Run::init_with` or
`Run::init_restart`, which call it and allocate what the outputs need. (ADR-0003, ADR-0038,
point 4, `crates/solver/src/cli.rs`)

## interior cell

A cell of a block that is not a ghost cell. Outputs hold interior values only. (`base::rows`,
ADR-20261217-0001, point 3)

## kernel

A numerical function of the crate `kernels`, which is `no_std` and allocates nothing. A
reconstruction or an update works on rows. The physics of one face, such as a Riemann solver, takes
named states and is called in a loop over a row. (ADR-0003, ADR-0043, points 2 and 3)

## limiter

A slope limiter: it gives the slope of a cell's linear profile from the cell's two one-sided
differences. What keeps a state positive is a "positivity limiter".
(`crates/kernels/src/limiter.rs`)

## operating error

A failure that a correct program can meet, such as an invalid configuration or a full disk. It is
returned as a `Result`. (`TIGER_STYLE.md`, Errors)

## output

Something that a run writes, named in the configuration as `[output.<name>]`, with a kind and an
interval. (ADR-20261217-0001, point 1)

## pencil

A contiguous 1D run of cells along the direction of a sweep, ghost cells included, into which y and
z data would have to be copied. nami's kernels do not use pencils: they read row stencils in place.
(ADR-0003, amended by ADR-0043)

## per-block backstop

The solver's check, at init, at a restart and before each step, that the interior state of every
block is finite and admissible. It is no assertion: it returns an error that names the block and the
cell. It does not cover what a step computes, such as the fluxes; the "backstop" of each row does.
(`crates/solver/src/time_loop.rs`, ADR-20261215-1518)

## phase

One of the fixed parts of a stage, such as the ghost cells, the fluxes or the update. A phase
finishes on every block before the next one starts, until M7. (ADR-0038, points 5 and 6,
`docs/ARCHITECTURE.md`, § 4(c))

## physical flux

The flux function F·n of the equations, evaluated at one state: `flux_physical` in the code. Plain
"flux" is the numerical flux. (`TIGER_STYLE.md`, Naming, `crates/kernels/src/system.rs`)

## positivity limiter

A named, counted part of a higher-order scheme that keeps values such as the density positive.
(ADR-0036, point 2)

## programmer error

A state that a correct program cannot reach, such as a negative density after an update. An
assertion stops the run. (`TIGER_STYLE.md`, Errors)

## reference

What a numerical result is checked against, such as an exact solution, a manufactured solution or
reference data, anchored outside the agent swarm. The research literature calls it an "oracle".
References live in the crate `reference`. (ADR-0007, ADR-0015, point 2)

## Riemann solver

What gives the numerical flux at one face from the states on its two sides.
(`crates/kernels/src/riemann.rs`)

## row

The cells of a block along x at one (j, k), contiguous in memory. The loops over cells and
faces run along rows, whatever the direction of the sweep. (ADR-0043, `base::rows`)

## row stencil

The rows that a sweep along y or z reads side by side, at neighbouring j or k, each contiguous in
i. (ADR-0043, point 2)

## stage

One evaluation of the fluxes and the update within a step, with its own coefficients in the
integrator's table. Forward Euler has one per step, SSP-RK2 two. (ADR-0037, point 2, ADR-0038,
point 5)

## state

The values of an equation system's variables, conserved or primitive. At a cell or on one side of a
face it is a struct with named fields, and in a block one array per variable. (ADR-0043, points 1
and 3)

## step

One advance of the solution by the time step Δt, made of the integrator's stages.
(ADR-0038, point 5)

## sweep

The pass of a kernel over the faces normal to one direction. In every direction it loops over i.
(ADR-0043, point 2)

## threshold

A tolerance or bound of a reference test, owned by a human: a documented constant in
`crates/reference/src/thresholds.rs`. (ADR-0007, amended by ADR-0042)

## tier

The class of a reference test, which decides how it compares and who may change it: invariants,
symmetry and determinism, convergence order, exact solutions, and reference regression.
(ADR-0007, Reference tiers)

## time step

The length Δt of a step, a minimum over all blocks. The advance itself is a "step".
(ADR-0038, point 5)
