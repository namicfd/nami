# ADR-0042: Verification strategy

- Date: 2026-11-26
- Deciders: maintainer
- Amends: ADR-0007 (thresholds as Rust constants; Athena++ as a second source of
  reference data) and ADR-0001 (the pinned Athena++ of ADR-0034 point 8 becomes a
  reference-generation tool beside SymPy and PyClaw)
- Summary: Check suites chosen by declared properties, owned by `reference`. An outside anchor per
  system, Athena++ as a second source of reference data, bitwise architecture tests, a split gate,
  thresholds as Rust constants. Amends 0007 and 0001.
- Changed: 2026-12-22, #1103, ruled by the maintainer: what the two bitwise tests need for
  constrained transport
- Changed: 2026-12-23, #1123, ruled by the maintainer: Amends and the Summary are not conditional,
  since the ADR is in force (ADR-20261129-1613, point 4)
- Changed: 2026-12-24, #1271, ruled by the maintainer: point 2, the anchors of shallow
  water's source term ([question 2 of the M3 plan](https://github.com/namicfd/nami/pull/1235#issuecomment-8025869016));
  point 4, shallow water is rotated between x and y only
  ([question 8](https://github.com/namicfd/nami/pull/1235#issuecomment-8034522267))
- Changed: 2026-12-31, #1327, ruled by the maintainer: point 4, which rotations are bitwise, and the
  embedding compares the steps of both runs, where the test fixed Δt
  ([question 3 of the M4 plan](https://github.com/namicfd/nami/pull/1296#issuecomment-8061523605))
- Changed: 2027-01-02, #1402, ruled by the maintainer: point 5, the polynomial vortex; Enforcement,
  the checks that exist now, and the tolerance rule's row in `PLANNED`
- Changed: 2027-01-02, #1403, ruled by the maintainer: Enforcement, `tier-tag` reads the solver's
  reference tests, where a test that belongs to no tier says so

## Context

ADR-0007 defines nami's references: a code-owned crate, references that land before the feature
they test, anchors outside the swarm, and tiers. ADR-0036 adds that every combination the
configuration can select is verified. ADR-0035 to ADR-0041 bring multi-D, AMR, ranks and restarts.
A suite that an implementer wires in by hand, check by check, would not scale to that, and an
implementer who chooses which checks to run can leave out the one that fails.

ADR-0007 also puts thresholds in `reference/thresholds.toml`. Reading TOML needs a parser, and
ADR-0001 rules out a crate. The closed PR #4 proposed Rust constants instead (its ADR numbered 0016).

## Decision

1. **Check suites are chosen by declared properties.** `reference` defines one contract per
   equation system. Each supported combination has one row in a table in `reference` that names
   it and declares its properties (formal order, TVD, positivity-preserving, well-balanced,
   divergence-free). `reference` maps properties to checks; divergence-free maps to ADR-0007's
   ∇·B invariant. The test that instantiates every combination (ADR-0037) looks up each
   combination's row and fails if it has none. So an implementer cannot pick the checks, and
   cannot change what a combination claims without a change to `reference`, which the
   maintainer approves. A combination that claims too little, such as PLM declared first order,
   is caught there, at review.
2. **An outside anchor for every system:**
   - advection: the exact solution;
   - Burgers: the exact Riemann solution and Rankine–Hugoniot speeds;
   - Euler: Toro's tables;
   - shallow water: the exact dam break and the lake at rest; for its source term, which is the
     bed's, the exact steady flow over a bump and the exact wave on a uniform slope;
   - MHD: Ryu–Jones Riemann problems and linear waves against Athena++'s published thresholds;
   - other source terms, curvilinear coordinates and diffusion: SymPy-generated manufactured
     solutions.
3. **Athena++ is a second source of reference data,** besides PyClaw, for MHD and constrained
   transport. It is pinned, its data is committed with provenance, and only a maintainer-approved
   PR regenerates it.
4. **The architecture's bitwise tests:**
   - 1D embedded in 3D, on a Cartesian grid uniform in y and z. It holds only if both runs use
     the same Δt (the 3D CFL condition also sees the transverse directions, so the test compares
     the steps of both runs) and the Cartesian update is written per direction as (Δt/Δxₐ) times
     the flux difference, so that it reduces exactly to the 1D form. This covers cell-centred
     schemes.
     With constrained transport (M5), By and Bz come from corner electric fields that average
     face fields, and that average does not round to the 1D field;
   - rotation by a cyclic permutation of the axes, for exactly these: every 1D problem along each
     axis, and a 2D problem from (x, y) to (y, z). In (z, x) a 2D problem differs by round-off,
     since the update adds the axes' differences in the order x, y, z. It holds for cell-centred
     schemes only if the face frame orders the transverse components cyclically (for a y face:
     z, then x) and cell-level norms such as |v|² and |B|² add their squared components in an
     order that no permutation changes, such as smallest first. Shallow water is rotated between
     x and y only, since z is its vertical;
   - constrained-transport combinations are left out of these two tests until M5's plan shows how
     they hold. Writing the corner formula as the 1D field plus terms that are exactly zero needs
     data uniform in y and z, and a Riemann solver whose electric field for equal left and right
     states is bitwise the cell-centred one, which HLL's and HLLD's are not (a Roe- or LLF-type
     flux is): HLLD's contact speed for equal states is not bitwise the velocity. For rotation,
     constrained transport adds to the conditions of the cell-centred schemes only that the corner
     sums are written in cyclic axis order (Ez: x then y, Ex: y then z, Ey: z then x). That does
     not depend on the Riemann solver, so an HLL or HLLD scheme can meet it. ADR-0007 asks for the
     rotation test to be bitwise, so M5's plan either makes it hold for constrained transport or
     proposes an amendment;
   - full refinement against a uniform mesh;
   - decomposition (ADR-0039) and restart (ADR-0041);
   - conservation across levels with the exact accumulator.
5. **Benchmark problems are regression references:**
   - Sod, Shu–Osher, Woodward–Colella blast, double Mach reflection, Kelvin–Helmholtz, polynomial
     vortex;
   - Brio–Wu, Orszag–Tang, rotor, MHD blast, field loop, oblique linear waves.
6. **The gate is split:**
   - before merging: a fixed, deterministic sample at coarse resolution;
   - after merging: the full matrix and mutation testing, with automatic revert (ADR-0009).
7. **Thresholds are Rust constants** in `crates/reference/src/thresholds.rs`, each with a doc
   comment that derives it. There is no `thresholds.toml`.

## Enforcement

- CODEOWNERS on `crates/reference/` and `tools/` (ADR-0008), which covers the suites, the
  thresholds and the reference data.
- The table of combinations and their properties, and the mapping from properties to checks,
  live in `reference`, so a solver PR cannot change which checks run without a protected change.
  The solver's reference tests, `crates/solver/tests/<system>_reference.rs`, fail for a combination
  of the solver that has no row, and tidy's `combination-listed` keeps each combination on the list
  that they run (ADR-0037).
- Tidy's `tier-tag`: each test below a `tests/` directory of `crates/reference`, and each test of a
  `crates/solver/tests/*_reference.rs`, names its tier in its goal comment. A test in the solver's
  files that compares no result of a scheme with a reference, such as one that a bad state is
  refused, belongs to none of ADR-0007's tiers and says `no tier` with the reason. The rule does
  not read the tests in `crates/reference/src/`, most of which test the checks and the solutions
  themselves.
- The planned tidy rule `test-tolerance` will reject a float literal used as a tolerance in a test
  outside `thresholds.rs`. It is a row of `PLANNED` in `xtask/src/tidy/registry.rs` and a task of the
  guardrails plan. Until it is built, review holds the rule, which `TIGER_STYLE.md` states under
  "No magic tolerances".
- ADR-0009's post-merge job runs the full matrix and the mutation tests.

## Consequences

- Wiring a new combination costs one line, and its checks follow from what it claims.
- Claiming a property costs the checks that come with it. A combination that claims less is
  checked less, so the maintainer's review of `reference` watches the declared properties. No
  mechanism derives them from the component types yet.
- The full matrix runs after merging. A bug that only a rare combination shows can reach `main`
  for one post-merge run, and is then reverted automatically.
- Rust constants need a recompile to change. That is fine for values only a human may change.

## Alternatives considered

- **Each solver PR wires its own checks.** Rejected. The implementer chooses what is tested.
- **`thresholds.toml` read by the solver's configuration parser.** Rejected. The references would
  depend on code they check.
- **PyClaw as the only source of reference data.** Rejected for MHD. Athena++ is the more natural
  independent implementation of constrained transport.
- **The full matrix in the merge gate.** Rejected. It would break ADR-0009's budget as the menu
  grows.

## Evidence

- Toro, *Riemann Solvers and Numerical Methods for Fluid Dynamics*, 3rd ed., tables for tests 1–5.
- Ryu & Jones 1995, ApJ 442, 228 (MHD Riemann problems).
- Athena++'s linear-wave regression thresholds (ADR-0007, Evidence).
- The closed PR #4 and its ADR numbered 0016 (`git fetch origin pull/4/head`).
- The maintainer's answers in the architecture discussion of 2026-11-26.
