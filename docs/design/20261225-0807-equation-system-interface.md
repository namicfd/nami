# ADR-20261225-0807: The equation-system interface after four systems

- Date: 2026-12-25
- Deciders: maintainer
- Amends: ADR-0037 (point 2: the equation system also says which states are admissible, the
  equation of state has no trait, a `SourceTerm` belongs to a sweep, and `Coordinates` has no
  geometric source before M6; point 3: shallow water has two vector components)
- Summary: The review of the equation-system traits across advection, Burgers, Euler and shallow
  water. The traits stay as they are, but for `Coordinates::geometric_source`, which is gone until
  M6 designs it. Frozen means that a pull request which changes a listed trait edits this ADR.
- Changed: 2026-12-31, #1336, ruled by the maintainer: the Summary, the Context, points 2, 8 and 11
  and Alternatives, `Coordinates::geometric_source` is gone and leaves the list

## Context

ADR-0035 asks for a review of the equation-system interface once four systems use it, and before
MHD (M5) builds on it. `docs/ARCHITECTURE.md` § 2 says that the interface is frozen after it.

The review read the traits in `crates/kernels`, their implementations and their callers in
`crates/solver`. The four systems have 1, 1, 5 and 4 variables. They cover a linear and a
nonlinear scalar, a system with an equation of state, and one with a source term and a variable
that is constant in time. All of them run through one time loop, with LLF and HLLE written once.
No system needed a special case in the solver beyond its names and its `Variables`, which map its
states onto a block's rows and list the directions it runs along.

What did not fit at once is small: shallow water's vectors have two components, its bed is a
constant that travels as a variable, and only tests called `Coordinates::geometric_source`.

**Facts and judgements.** What is said below about today's code was read in it. What is said about
MHD, gravity and curvilinear coordinates is a judgement: no code for them exists.

**The code owner decided the four choices** that the review put to them, on 2026-12-25: what the
freeze covers (point 1), where the bed lives (point 5), what `SourceTerm` is for (point 7) and that
`geometric_source` goes (point 8).

## Decision

1. **Frozen** means: this ADR lists the traits, and a pull request that adds, removes or changes a
   member, a bound or an obligation of one, or adds a trait to the list, edits this ADR in the same
   pull request. Such a change is the maintainer's decision: this file is protected, so the pull
   request waits for the code owner. No check compares the code with the list. Free to change
   without an edit here:
   - the body of any function, and a new system, solver or source term behind a listed trait;
   - what a listed function does where a result is too large for an `f64`, and who checks it. The
     documentation of `EquationSystem::flux_physical` and `kernels::riemann` says that, under
     ADR-20261215-1518;
   - `solver::problem::Variables`. It belongs to the solver, and M4's plan extends it for several
     axes (`m4-multi-axis`).

2. **The list,** with the types in the signatures of each trait:

   | Trait in `kernels` | What it holds | Verdict |
   |---|---|---|
   | `system::FaceFrame` | to the face frame and back | stays |
   | `system::Finite`, `system::Zero` | what a generic solver asks of a flux | stay |
   | `system::EquationSystem` | the types, conversions, physical flux, `signal_speed_max` | stays |
   | `system::WaveSpeedBounds` | bounds on the fan, a state's signal range | stays |
   | `system::AdmissibleStates` | which states are physical, and the variable at fault | stays, apart |
   | `riemann::RiemannSolver<E>` | one flux per face, with the flag of its checks | stays |
   | `source::SourceTerm<E>` | the source of a cell in one sweep, with its flag | stays, narrow |

   `Reconstruction`, the integrators and `Coordinates` know no equation system, so they are not on
   the list.

3. **What every system must do,** beyond the signatures:
   - the conversions undo each other up to rounding, and a conserved state that
     `inadmissible_variable` does not refuse converts to an admissible one;
   - the face frame only moves values, and the way back undoes it bit for bit. The conversions
     give the same bits in every frame, without which a rotated problem would not keep its bits;
   - `signal_range` is ordered and lies within `signal_speed_max` of 0;
   - `signal_speeds` holds every wave of the fan and the `signal_range` of both states, or is
     `UNBOUNDED`. The first half is a proof that each system owes (ADR-0036, point 2);
   - the generic solvers give the physical flux between equal states, up to rounding.

4. **The face frame stays a trait of each state,** with no fixed number of components. A system
   with three permutes them in cyclic order. Shallow water has x and y, swaps them for a y face and
   refuses a z face, and init refuses z as an active axis. A third component that is always 0 would
   add a variable to every pool and buy nothing.

5. **A variable that is constant in time stays in the conserved state,** with zero flux, as the bed
   is. Its speed, 0, is no part of the signal range or the fan, since no physical flux depends on
   it. LLF and HLLE would give it a flux where it jumps, so a solver for such a system hands them
   the same value on both sides, as `Hydrostatic` does.
   Outputs, checkpoints, ghost cells and reconstruction carry it without new code, and M4's exchange
   between blocks will. The cost is memory and updates: 20 values per cell in the pools of a 1D run
   where a static field would need 16. By M4's plan, which adds a pool of fluxes and one of sources
   for a second axis, 28 where it would need 22. Only shallow water pays, which is there to test the
   abstractions (ADR-0035, point 3). The question comes back with the first plan that needs a static
   field for another system, such as well-balanced gravity (ADR-0036, point 3).

6. **`AdmissibleStates` stays a trait of its own** beside `WaveSpeedBounds`, as a part of the
   equation-system point. The solver and HLLC ask for it, and LLF and HLLE do not.

7. **`SourceTerm` is for sources that balance a flux difference.** It sees the states at a cell's
   two faces along one sweep, and is in units of a flux difference. That is what a bed needs, and it
   lets the lake at rest balance: bit for bit where the sums and differences of h and b are exact in
   `f64`, and up to rounding elsewhere.
   - It does not fit friction, a gravity given as a density, or a user's source. They need the
     cell's own state, its position or the time. They also act once per cell, while a `SourceTerm`
     acts once per sweep, so with two active axes such a source would be added twice.
   - They get an interface of their own with the first plan that has one, as a second trait of the
     source-term extension point. Tuples (ADR-0037) come with the second source of a kind.
   - A system in curvilinear coordinates whose source balances a pressure needs the face areas too.
     No plan has one.

8. **`Coordinates::geometric_source` is gone.** Only tests called it, its one implementation
   outside them returned `None`, and its own documentation expected another signature. Curvilinear
   coordinates keep their geometric source (ADR-0035, point 1): M6's plan designs the interface and
   adds it here.

9. **The equation of state gets no trait yet.** The code owner's answer to the M2 plan's question 2
   holds: the γ-law lives in Euler's parameters, and a trait comes with the second adiabatic
   equation of state. MHD with the γ-law is not that: it can share Euler's formulas as plain
   functions.

10. **What MHD needs, as far as this review can tell,** changes no trait on the list:
    - *The normal magnetic field.* The primitive state holds all three components, and the solver
      writes the face's value into the normal one of both sides before it calls the Riemann solver.
      That needs one new function, on a small trait that MHD alone implements.
    - *Constrained transport* takes the electric fields on the faces from the fluxes of the
      transverse field, which `RiemannSolver` returns. Those on the edges are M5's to design.
    - *HLLD* is an implementation of `RiemannSolver`, as HLLC is.
    - **The open point is the bounds.** Euler's and shallow water's rest on published proofs. This
      review looked for none for MHD. M5's plan has to name one, or put the obligation of point 3 to
      the maintainer.

11. **One small task followed,** `geometric-source-removal` in M4's plan. It removed
    `geometric_source`, with its test and the implementations in tests. `FaceFrame`'s documentation
    no longer says that every implementation uses `Direction`'s permutation of three components, and
    the traits' documentation states what point 3 adds to it.

## Enforcement

- **The test** `every_system_passes_the_checks_of_the_interface`, in
  `crates/kernels/tests/equation_systems.rs`, runs the four systems through one set of checks of
  point 3. Its module doc says what it cannot show: that the bounds hold every wave, and that the
  physics is right. The unit tests of each system and `reference` are for those.
- **The compiler** holds the signatures. The flags of LLF and HLLE check the ranges at every face of
  a run that uses them, in every build (ADR-20261215-1518).
- **CODEOWNERS** on this file. That a pull request which changes a listed trait also edits this ADR
  is checked in review only.

## Consequences

- MHD starts from interfaces that four systems use, and M4 can call them once per axis as they are.
- A change to a listed trait costs one edit here and the code owner's approval.
- A user cannot write a source term given as a density yet, though ADR-0037 promises user source
  terms. The first plan that needs one brings it.
- Nothing in the types ties `Hydrostatic` to `BedSource`: a combination could name one without the
  other. `solver::problem::COMBINATIONS` lists the supported ones, and each runs against its row.
- **Not covered, since nothing needs it yet:** the eigenvectors for characteristic reconstruction, a
  reflecting boundary, which has to know the normal component of each vector, and passive scalars.

## Alternatives considered

- **For point 1, no freeze, or a check that compares the traits with a stored list.** The code owner
  chose the list without a check, in the M3 plan's question 6.
- **For point 1, freeze `Variables` too.** Not chosen. It would catch a change to how systems meet
  the solver. But M4 is about to add to it, so its first use would be an approval that decides
  nothing.
- **For point 5, a static field per block.** Not chosen. It is exactly constant, where SSP-RK3 can
  move the bed by an ulp or two, and it takes less memory. But it is a new kind of block data, with
  its own ghost cells, output, checkpoint and reconstruction, designed from one example.
- **For point 7, pass the cell's state, length, position and time now.** Not chosen. User sources
  could then be written before a plan asks for them. But no source would use them, the integrators'
  tables have no stage times, and the sum over sweeps stays wrong for a density.
- **For point 8, keep `geometric_source` as a placeholder outside the freeze.** Not chosen. It costs
  nothing today, and removing it deletes a test, which needs the `changes-tests` label. But every
  implementation of `Coordinates` would have to write a method that nobody calls, and M6 would
  replace it.
- **Merge `AdmissibleStates` into `EquationSystem`,** since all four systems implement both.
  Rejected. It saves a trait bound. But a generic solver would ask for more than it uses.
- **Derive `signal_speed_max` from `signal_range`,** whose larger magnitude it is in all four
  systems. Rejected. It saves a function per system. But nothing has gone wrong with the two, and
  the test holds them together.

## Evidence

- The code owner's decisions of 2026-12-25 on points 1, 5, 7 and 8, each as the review recommended,
  relayed by the Chief of Staff's session. The description of the pull request that adds this ADR
  records them, and the code owner's approval of it puts the ADR in force (ADR-20261129-1613).
  For point 8, M4's plan ("Open questions for the code owner") also records the removal, as part of
  the ruling in <https://github.com/namicfd/nami/pull/1296#issuecomment-8061523605>.
- `crates/kernels/src/{system,riemann,source,coordinates,advection,burgers,euler,shallow_water}.rs`,
  `crates/solver/src/{problem,time_loop}.rs`, read on 2026-12-25 with all 14 shallow water
  combinations in place.
- The counts of point 5: the solver holds the state, two more registers, the fluxes and the sources,
  which is 5 pools of 4 variables against 5 of 3 and one field. With a second axis it is 7 pools
  (`docs/exec-plans/active/m4-multi-dimensional/plan.md`, `m4-multi-axis`).
- The M3 plan, `docs/exec-plans/active/m3-shallow-water/plan.md`, questions 1 and 6, answered in
  <https://github.com/namicfd/nami/pull/1235#issuecomment-8025869016>; the M2 plan's question 2,
  answered in <https://github.com/namicfd/nami/pull/1012#issuecomment-7977498911>.
