# TigerStyle for nami

> Status: **draft for maintainer review.** This file is code-owned (ADR-0008). Agents may propose
> changes through a PR; they do not edit it directly.

This is nami's coding style: [TigerBeetle's TigerStyle](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/TIGER_STYLE.md)
(Apache License 2.0, retrieved 2026-11-25), translated from Zig to Rust and extended for numerical
code and for a codebase written mostly by AI agents. Where a rule comes from TigerStyle, it keeps
TigerStyle's reasoning. Where nami deviates or adds a rule, it says so and says why.

This file is the long-form reference. `AGENTS.md` carries only the one-line rules. The decisions
behind them are in `docs/design/` (ADRs).

**What the rules cover.** `crates/` and `apps/` follow all of this file. The tools (`xtask`,
`agent-token`, `task-model` and `lints`) follow it in spirit, and their checks are a baseline:
formatting, compiler warnings, a short lint table in their own manifests, and the rules of
`cargo xtask tidy` that apply everywhere (ADR-20261223-0701).

**How rules are enforced.** Each rule ends with tags naming the mechanisms that enforce it. A test
holds the `clippy` and `rustc` tags to the workspace lint table, and another,
`strict_rust_rules_are_tagged` in `xtask/src/tidy/registry.rs`, requires a tag for each check that
it lists. No check compares the others with the tooling, so a PR that adds or removes a check
updates them here. `cargo xtask rules` prints what is behind the tags.

A rule here states the rule, its reason and its tags, with an example where one helps. What a
mechanism sees and misses, its exemptions and its known gaps, is in what `cargo xtask rules`
prints, generated from each rule's registry row and each lint's doc comment. Tightening a check
then leaves this file alone.

| Tag | Mechanism |
|---|---|
| `[compiler]` | rustc itself: types, `no_std`, and its default lints, which `-D warnings` turns into errors |
| `[clippy:<lint>]` | a clippy lint set to `warn` or `deny` in the workspace lint table, with `clippy.toml` (ADR-0006). `[clippy:pedantic]` stands for a lint of the pedantic group |
| `[rustc:<lint>]` | a rustc lint set to `warn` or `deny` in the workspace lint table |
| `[tidy:<rule-id>]` | a rule of `cargo xtask tidy` (ADR-0006) |
| `[dylint:<lint>]` | a lint of the project dylint library (ADR-0006) |
| `[reference:<check>]` | a check of the reference suite, `crates/reference`, by the name that its `ERROR` line prints. `crates/solver/tests/` run it on each combination whose row selects it (ADR-0042) |
| `[fmt]` | `cargo xtask fmt --check`, with the nightly that `lints/rust-toolchain.toml` pins (ADR-0033) |
| `[deny]` | `cargo-deny` (ADR-0001) |
| `[planned:<id>]` | a mechanism that is promised but not built yet; each has a task in `docs/exec-plans/` |
| `[review]` | judgement: AI reviewer and human review (ADR-0008) |

If a rule has no mechanism, it is marked `[review]`. A rule that keeps getting broken in review is
a candidate for a mechanism.

## Why have style?

Another word for style is design. Our design goals are **safety, performance and developer
experience, in that order.** All three matter. Good style advances them, and readability is a means
to those ends, not an end in itself.

For nami, safety has a specific meaning. A crash is a liveness bug. **A plausible wrong answer is a
correctness bug, and it is the one that matters most.** A solver that runs, produces smooth-looking
fields, and quietly drops a source term or applies a boundary condition on the wrong side is worse
than one that crashes. The literature on LLM-written simulation code names exactly this as the
dominant failure (ADR-0007). Most of the rules below exist to turn silent wrong answers into loud
failures.

## Simplicity and elegance

Simplicity is not the first attempt but the hardest revision. It takes thought, several passes, and
sometimes throwing one away. An hour of design is worth weeks in production, and for nami a day of
thinking about a discretisation is worth weeks of chasing why a convergence test reads 1.7 instead
of 2.

In numerical code, simplicity usually means:

- **One equation, one function.** The code mirrors the discretisation as written in the plan or the
  paper, and cites it (`// Toro (2009), eq. 10.67`).
- **Few abstractions, each earning its place.** A trait for an equation system (`EquationSystem`
  with a const `NVAR`) makes the domain clearer. A tower of generic traits for "flexibility" does
  not. Abstractions are never zero-cost: every one is a place for a leak. `[review]`

## Zero technical debt

What could go wrong is a better question than what went wrong, because code is cheaper to change
while it is hot. nami has a **zero technical debt** policy: do it right the first time, because the
second time may never come.

- No `TODO`, `FIXME`, `XXX` or `dbg!` on `main`. Unfinished work lives in a task
  (`docs/exec-plans/`), not in a comment. `[tidy:debt-marker]` `[clippy:dbg_macro]`
- No quadratic algorithms where linear ones exist, no hidden copies in hot loops, no "temporary"
  workarounds. `[review]`

**For agents in particular.** A rule that blocks you is information, not an obstacle. Do not route
around it:

- **Never silence a lint.** `#[allow]` is banned. `#[expect(lint, reason = "...")]` needs a real
  reason and counts against a budget that only the code owner's approval raises.
  `[clippy:allow_attributes]`
  `[clippy:allow_attributes_without_reason]` `[tidy:expect-budget]`
- **Never loosen a tolerance, threshold or reference value** to make a test pass. They are
  human-owned (ADR-0007), and edits to `crates/reference/` wait for the code owner (ADR-0015).
  `[review]`
- **Never clamp, floor or "sanitise" a value to make a test pass** (see *Physical admissibility*
  below).
- If a rule is wrong for your case, stop and propose an ADR. That is the only sanctioned way to
  change a rule.

## Safety

> "The rules act like the seat-belt in your car: initially they are perhaps a little uncomfortable,
> but after a while their use becomes second-nature and not using them becomes unimaginable."
> — Gerard J. Holzmann

TigerStyle starts from NASA's [Power of Ten](https://spinroot.com/gerard/pdf/P10.pdf). In Rust:

### Control flow

- **Use only simple, explicit control flow.** `[review]`
- **Do not use recursion,** direct or mutual. This guarantees that everything that should be
  bounded is bounded. The one exception is the drop glue of a type whose doc names the constant
  that caps how deep its values nest, and only where the walk of what the type holds finishes
  (ADR-20261202-0649, point 2). `[dylint:nami_recursion]`
- **No `dyn Trait` and no function pointers outside `xtask`.** Static dispatch keeps the call
  graph fully resolvable for the recursion check and keeps inner loops free of indirect calls.
  Exempt are inline `#[cfg(test)]` modules, the test programs of ADR-20261204-1111 (point 3)
  and the excused functions of its point 4; integration tests are not.
  `[tidy:kernel-indirection]`
- **No `async`.** Functions run to completion, so precondition assertions hold for the whole
  function. `[tidy:async]`
- **No escape hatches.** `std::process::exit`, `std::process::abort`, `std::mem::forget`, the
  `leak` of `Box`, `Vec` and `String`, and the detached spawns `std::thread::spawn` and
  `thread::Builder::spawn` leave the program in a state that no check sees. Return an `ExitCode`
  or an error, fail with an assertion that says what failed, let values drop, and run threads in
  `std::thread::scope`. Threads need an ADR of their own (ADR-0033).
  `[clippy:disallowed_methods]`
- **No shared ownership, no shared mutable state and no declarative macros in nami's crates.**
  `Rc`, `Arc`, `Cell`, `RefCell`, `Mutex`, `RwLock`, `OnceLock`, `LazyLock` and `macro_rules!`
  hide data flow and control flow from the reader and from the checks. Give each value one owner
  and pass `&` or `&mut`; write a function, a generic or a trait instead of a macro. The counting
  allocator's thread-local counter in `alloc-guard` is the one `Cell` (ADR-0033).
  `[tidy:shared-state-type]`
  `[tidy:shared-state-cell]` `[tidy:declarative-macro]`

### Put a limit on everything

Every loop, every iteration and every buffer has a fixed upper bound. Violations then fail fast
instead of hanging.

- **Prefer `for` over a bounded range or a slice iterator.** `loop` and `while` are banned, and so
  is `for` over an iterator that never ends. A `for _ in 0..LIMIT` with an assertion after the
  loop is almost always clearer anyway. `[tidy:unbounded-loop]` `[review]`
- **Iterative methods name their limit and assert convergence.** This applies to Newton for the
  exact Riemann solver, fixed-point iterations and implicit sources. Running out of iterations is a
  crash, not a silent "best effort":

  ```rust
  /// Upper bound on Newton iterations for the star-region pressure.
  const PRESSURE_ITERATIONS_MAX: u32 = 32;

  /// Relative change in pressure below which the Newton iteration has converged.
  const PRESSURE_TOLERANCE_RELATIVE: f64 = 1.0e-12;

  /// Solves `f(p) = 0` for the star-region pressure by Newton iteration.
  pub fn pressure_star<Residual: Fn(f64) -> (f64, f64)>(
      pressure_guess: f64,
      residual: Residual,
  ) -> f64 {
      assert!(pressure_guess > 0.0, "initial pressure guess must be positive");

      let mut pressure = pressure_guess;
      for _ in 0..PRESSURE_ITERATIONS_MAX {
          let (value, derivative) = residual(pressure);
          assert!(derivative > 0.0, "pressure function is monotone increasing");
          let pressure_next = pressure - value / derivative;
          let change_relative = (pressure_next - pressure).abs() / pressure;
          pressure = pressure_next;
          if change_relative < PRESSURE_TOLERANCE_RELATIVE {
              assert!(pressure > 0.0, "converged pressure must be positive");
              return pressure;
          }
      }
      panic!("pressure iteration did not converge in {PRESSURE_ITERATIONS_MAX} iterations");
  }
  ```

- **The time loop is bounded too.** It runs `for step in 0..steps_max` and stops when the end time
  is reached. Hitting `steps_max` without reaching the end time is reported as an error, never
  ignored. `[review]`

### Integer types

- **Use explicitly sized types.** Indices and counts are `u32` newtypes (`CellIndex`, `FaceIndex`,
  `CellCount`). `usize` appears only inside `base::index` (ADR-0002). `[tidy:usize]`
  `[dylint:nami_usize_alias]`
- **No `as` casts.** Conversions go through named functions (`CellIndex::to_usize()`) or
  `try_from(..)` with an assertion. `[clippy:as_conversions]`

### Assertions

Assertions detect **programmer errors**. Unlike operating errors, which are expected and must be
handled, an assertion failure means the code is wrong, and the only correct response to wrong code
is to crash. Assertions downgrade catastrophic correctness bugs into liveness bugs, and they
multiply the bug-finding power of fuzzing and seeded simulation.

- **Assert all function arguments and return values, preconditions, postconditions and
  invariants.** A function must not operate blindly on data it has not checked. Assertion density
  must average at least two per function. `[tidy:assertion-density]`
- **Every assertion has a message** that states the expectation: `"density must be positive"`, not
  `"bad"`. `[clippy:missing_assert_message]`
- **Use `assert_eq!` for equality.** It prints both values on failure. `[tidy:assertion-shape]`
  `[review]`
- **Split compound assertions.** Prefer `assert!(a, ..); assert!(b, ..);` over
  `assert!(a && b, ..)`. Separate assertions are easier to read and say exactly which condition
  failed. `[tidy:assertion-shape]` `[review]`
- **Assert implications with a single-line `if`:** `if a { assert!(b, ".."); }`. `[review]`
- **Pair assertions.** Enforce each property on at least two code paths. For example, assert
  positivity of reconstructed states when the reconstruction produces them and again when the
  Riemann solver consumes them. Assert conservation totals after the update and again after the
  boundary fill. `[review]`
- **Assert relationships between compile-time constants.** These check the design before the
  program runs:

  ```rust
  /// Ghost cells on each side of a row.
  pub const GHOST_LAYERS: u32 = 2;
  /// Cells that the reconstruction of one cell reads, the cell itself included.
  pub const STENCIL_WIDTH: u32 = 5;
  const _: () = assert!(STENCIL_WIDTH == 2 * GHOST_LAYERS + 1, "stencil must fit the ghost layers");
  ```

- **Assert both the positive space and the negative space.** Assert what you expect, and also what
  you do not expect, because interesting bugs happen where data crosses from valid to invalid.
  Tests must likewise cover invalid inputs and states that are about to become invalid, not only
  valid data. `[review]`
- **Place assertions by cost** (ADR-0004):
  - `assert!` at function boundaries, before loops and once per step. Length and range asserts
    before a loop are free or faster, because they let the compiler drop bounds checks.
  - `debug_assert!` only for per-cell checks inside hot loops in `kernels`.
  - A per-row `assert!` backstop, such as "all finite, density > 0", written as a vectorisable
    reduction.

  `[tidy:debug-assert-placement]` `[tidy:kernel-shape]` `[review]`
- **No unchecked hints.** `assert_unchecked`, `unreachable_unchecked` and `get_unchecked` are
  unsafe, and `unsafe` exists only in the test allocator crate (ADR-0014). If the optimiser
  needs a fact, a real `assert!` provides it. `[rustc:unsafe_code]` `[tidy:unsafe]`
- **Assertions are a safety net, not a substitute for understanding.** References and fuzzers can show
  that bugs are present, never that they are absent. So:
  1. Build a precise mental model of the numerics first: the equations, the discretisation, the
     stability limit.
  2. Encode that model as assertions.
  3. Write code and comments that explain and justify the model to your reviewer.
  4. Let the references and the seeded simulation be the final line of defence.

### Errors

- **Operating errors are values. Programmer errors are crashes.**
  - Invalid user input (a configuration with a negative CFL number, unreadable initial data, a full
    disk) is an operating error. Return a `Result` with a typed error and handle it.
  - An inadmissible state *inside* the solver (negative density after an update, a NaN flux, a time
    step that violates the CFL limit computed for it) means the code or its stability analysis is
    wrong. Assert.
- **All errors are handled.** No `unwrap()`. No `let _ =` on a `Result`. No ignored
  `#[must_use]` values. A value dropped on purpose names its type, `let _: String = ...`, so
  that a `Result` cannot hide behind `_`. `expect("...")` is allowed only where the failure is a
  programmer error, and the message says why it cannot happen. `[clippy:unwrap_used]`
  `[clippy:let_underscore_must_use]` `[clippy:let_underscore_untyped]` `[rustc:unused_results]`
  `[review]`

  An analysis of production failures in distributed systems found that 92% of catastrophic failures
  came from incorrect handling of non-fatal errors
  ([Yuan et al., OSDI 2014](https://www.usenix.org/system/files/conference/osdi14/osdi14-paper-yuan.pdf)).

### Memory

- **All memory is allocated during initialisation. Nothing is allocated, freed or reallocated
  afterwards** (ADR-0003).
  - `kernels` is `no_std` without `alloc` outside its tests, so `Vec`, `Box` and `String` do not
    exist in its library, and `extern crate alloc`, an `alloc::` path or `extern crate std`, which
    would bring them back, is rejected (ADR-0003, Enforcement). `[compiler]`
    `[tidy:alloc-free-crate]` `[tidy:crate-header]`
  - Elsewhere, `Solver::init()` sizes every field, ghost layer, scratch row and output buffer
    once. `[review]`
  - The time loop allocates nothing. `[review]`
- **Storage that must not grow is `Box<[T]>`, not `Vec<T>`.** A boxed slice has no `push`, so the
  type itself documents and enforces the fixed size. `[tidy:vec-field]`
- **No hidden allocation in the data plane.** That means no `collect()`, `clone()` of buffers,
  `format!` or `to_string()` after init. Formatting for output happens in the control plane, into
  preallocated buffers. `[review]`

### Scope and size

- **Declare variables in the smallest possible scope, and keep as few in scope as possible.**
  `[review]`
- **Never shadow a name, not even to refine the same quantity.** Name each stage of a value
  instead: `line`, then `trimmed`; `text`, then `parsed`. (ADR-0033)
  `[clippy:shadow_unrelated]` `[clippy:shadow_same]` `[clippy:shadow_reuse]`
- **A function's body has at most 60 lines of code.** Blank lines and comments do not count. There
  is a sharp discontinuity between a function that fits on a screen and one you have to scroll.
  `[clippy:too_many_lines]`
  When splitting a function:
  - Aim for the inverse of an hourglass: few parameters, a simple return type, and a lot of meaty
    logic between the braces.
  - **Push `if`s up and `for`s down**
    ([matklad](https://matklad.github.io/2023/11/15/push-ifs-up-and-fors-down.html)). Keep all
    branching in the parent and move non-branchy work to helpers. In numerical code, choose the
    scheme, limiter or boundary type **outside** the cell loop (with `match` or generics), so that
    the inner loop is branch-free and easy to vectorise.
  - Centralise state changes. The parent holds the state. Helpers compute what should change and
    return it. Keep leaf functions pure.
- **Treat all compiler warnings at the strictest setting as errors from day one.** Never put
  `#![deny(warnings)]` in source. `[clippy:pedantic]` `[review]`

### External events and control flow

- **Do not act directly in reaction to external events.** The solver runs at its own pace.
  Snapshots, checkpoints, logging and signal handling happen at step boundaries chosen by the time
  loop, never from a callback in the middle of a step. This keeps control flow under our control,
  allows batching, and keeps the work per step bounded. `[review]`
- **Split compound conditions** into nested `if`/`else` blocks so that every case is visible, and
  ask whether each `if` needs a matching `else` that handles or asserts the other case. `[review]`
- **State invariants positively.** `if index < count { … } else { … }` is easier to get right than
  `if index >= count`. `[review]`
- **Pass options explicitly at the call site. Never rely on defaults.** Rust has no named arguments,
  so:
  - Solver and scheme configuration (CFL number, limiter, Riemann solver, γ, floors, output cadence)
    lives in plain structs whose fields are all written out at construction.
  - **No `Default` implementations and no `..Default::default()` for numerical configuration.** A
    silently defaulted γ = 1.4 or CFL = 0.9 is a latent wrong answer. `[tidy:default]`
  - **No `bool` parameters.** A choice between two behaviours is an enum with two named
    variants, so that the call site says which: `fill(Boundary::Reflecting)`, not
    `fill(true)`. (ADR-0033) `[clippy:fn_params_excessive_bools]`
- **Always say why.** Explaining the reasoning helps the reader understand, makes them more likely
  to comply, and gives them the criteria to judge the decision. Every non-obvious choice gets a
  comment. In numerical code, that comment usually cites an equation or a paper. `[review]`

## Numerical code

These rules are new; TigerStyle has nothing equivalent. They encode what goes wrong in
finite-volume codes, and especially in agent-written ones.

### Conservation and form

- **Updates are written in conservative flux-difference form**, in area/volume form
  `ū_i ← ū_i − (Δt/V_i) (A_{i+½} F_{i+½} − A_{i−½} F_{i−½})` (ADR-0035), which on a Cartesian
  grid is `ū_i ← ū_i − (Δt/Δx) (F_{i+½} − F_{i−½})`, with exactly one flux per face, shared by
  its two neighbouring cells. Discrete conservation then holds to round-off, and the references
  assert it. `[reference:conservation]`

  ```rust excerpt=crates/kernels/src/update.rs
  /// Applies the conservative update `ū_i ← ū_i − (Δt/V_i) (A_{i+½} F_{i+½} − A_{i−½} F_{i−½})`
  /// to one row, in place, for the sweep direction of `fluxes`.
  ///
  /// `state` holds the cells of the row that the sweep updates, from `sweep.cell_first` on along x,
  /// and `fluxes` one face flux on each side of each of them. Each cell's change comes from
  /// [`Coordinates::flux_change`]: in the area/volume form above, with `A` and `V` per unit of a
  /// cross-section across the sweep, or in a form of the coordinates' own, as Cartesian's
  /// `(Δt/Δxₐ) (F_{i+½} − F_{i−½})` (`crate::coordinates`). The flags that `flux_change` returns
  /// with each change, the coordinates' checks on the cell's areas, volume and time step, are
  /// folded with `&` and asserted once after the loop, in every build (ADR-20261211-1515).
  ///
  /// Conservation (`TIGER_STYLE.md`, Conservation and form): in a sweep along the row, each
  /// interior flux is shared by the two cells beside its face, so `Σ V_i ū_i` over the row changes
  /// only by `Δt A F` at the row's two ends, to round-off; with Cartesian coordinates `V_i` is a
  /// constant and this is the row total. In a sweep across rows no flux is shared within the row:
  /// each cell changes by its own flux difference, and the block's total is conserved when
  /// neighbouring rows share the flux row between them (`FaceFluxes::across_rows`).
  pub fn update_row<C: Coordinates>(
      coordinates: &C,
      sweep: Sweep,
      fluxes: FaceFluxes<'_>,
      state: &mut [f64],
  ) {
      let (direction, first) = (fluxes.direction, sweep.cell_first);
      // `FaceFluxes` holds as many high faces as low ones.
      assert_eq!(fluxes.low.len(), state.len(), "one flux per face: a low face for each cell");
      assert!(sweep.time_step > 0.0, "time step must be positive");
      assert!(sweep.time_step.is_finite(), "time step must be finite");
      let count = CellCount::from_usize(state.len());
      let end = first.along_x.value().checked_add(count.value());
      assert!(end.is_some(), "the row's positions fit in u32 (ADR-0002): {first:?}, {count:?}");
      let positions = [first.along_x, first.row.along_y, first.row.along_z];
      let [position_normal, _, _] = direction.to_face_frame(positions);
      assert!(position_normal.value() < u32::MAX, "the row's high faces fit in u32: {first:?}");
      assert!(coordinates.face_area(direction, first) > 0.0, "a face area must be positive");
      assert!(coordinates.cell_volume(direction, first) > 0.0, "a cell volume must be positive");

      let cells = state.iter_mut().zip(fluxes.low).zip(fluxes.high).zip(count.indices());
      let mut checks_pass = true;
      for (((value, &flux_low), &flux_high), offset) in cells {
          let along_x = CellIndex::new(first.along_x.value() + offset.value());
          let cell = CellPosition { along_x, ..first };
          let cell_fluxes = CellFluxes { flux_low, flux_high, time_step: sweep.time_step };
          let cell_change = coordinates.flux_change(direction, cell, cell_fluxes);
          checks_pass &= cell_change.checks_pass;
          *value -= cell_change.change;
      }

      assert!(
          checks_pass,
          "{direction:?} sweep, row from {first:?}: a cell failed the coordinates' checks on its \
           face areas, volume and time step; a release-checked build names the check",
      );
      assert!(all_finite(state), "updated state must be finite; NaN is always a bug (ADR-0005)");
  }
  ```

  This is `crates/kernels/src/update.rs`, the template to copy for a new kernel: a row kernel
  (ADR-0043), which sweeps one row of a block along x, y or z in place. It also shows the kernel
  conventions:
  - lengths and arguments asserted before the loop;
  - no raw indexing (zipped rows and typed indices, ADR-0043);
  - a free function over rows, primitives and small `Copy` structs that name its arguments,
    instead of `&self`, and generic over the coordinates;
  - a per-row backstop after the loop (ADR-0004);
  - names with qualifiers last.

  Its tests show the test conventions: exact expected bits, a check that the solution moved
  correctly, the conservation identity, and one test per assertion.

### Data access in kernels

- **Kernels access data only through row stencils, named state structs and typed gathers**
  (ADR-0003, as amended by ADR-0043):
  - rows of a block, each contiguous in i, zipped or read with `windows`, `array_windows` or
    `chunks_exact`; a sweep across rows reads the neighbouring rows in place, never a copy;
  - states with named fields, such as `Scalar { value }` in `kernels::advection`, for the
    physics of one face;
  - `field[CellIndex]` gathers for indirect access.

  Raw slice indexing is denied. `[clippy:indexing_slicing]`
- **Hot loops are free functions over rows, primitives and small `Copy` structs, without `self`.**
  The compiler then does not need to prove it can keep struct fields in registers, and a human
  reader can spot redundant work more easily. This is TigerStyle's rule, and it matches the row
  design. `[tidy:kernel-shape]` `[review]`

### Floating point

- **Results are bitwise reproducible across platforms** (ADR-0005):
  - Transcendental functions come only from `libm`, through `kernels::math`; the std methods are
    banned. `[clippy:disallowed_methods]` `[tidy:direct-libm]`
  - No `algebraic_*` operations. No fast-math of any kind. `[clippy:disallowed_methods]`
  - The smaller and the larger of two values come from `kernels::math::min` and `max`. They
    assert finite arguments and return the first of two equal ones, so the sign of a zero
    result is the same on every platform. `f64::min` and `max` return the other argument for a
    NaN, which hides it, and `f64::clamp` is a silent floor (see below). NaN is always a bug, so
    code asks `is_finite`, never `is_nan` (ADR-0033). `[clippy:disallowed_methods]`
  - No platform condition (`target_*`, `unix` or `windows` in a `cfg`) in `crates/` outside
    `kernels::math`. The one exception is the table in `solver` that records the build's target
    features (ADR-20261206-0045). `[tidy:target-cfg]`
  - `mul_add` is allowed where written explicitly. Never rewrite an expression into `mul_add`
    without a reason, because doing so changes results. `[review]`
  - **Sums use `sum_fixed`** (or `sum_compensated` where small terms matter), and conservation
    totals use `kernels::exact_sum` (ADR-0039). Never a naive fold.
    `[dylint:nami_float_reduction]` `[review]`
  - No iteration over `HashMap` or `HashSet`. `[clippy:iter_over_hash_type]`
    `[clippy:disallowed_types]`
- **NaN is always a bug.** Every state, flux and time step is finite, and that is asserted
  (per-step and per-row backstops, ADR-0004). Never test for NaN in order to skip or repair a
  value.
- **No magic tolerances.** Every epsilon is a named constant whose doc comment says where it comes
  from (for example "relative change below round-off for 64-bit pressure"). Test tolerances live in
  `crates/reference/src/thresholds.rs` (ADR-0042). `f64::EPSILON` is not a tolerance: it is the
  spacing at 1.0, not at your value. `[tidy:magic-tolerance]` `[review]`
  `[planned:test-tolerance]`
- **Do not compare floats with `==`** except against exact sentinels or in bitwise determinism
  tests, and say which one it is. `[clippy:float_cmp]` `[review]`
- **Guard every division by a quantity that can vanish** (density, pressure, wave-speed
  differences) with an assertion that it is positive or non-zero, placed before the division.
  `[review]`

### Physical admissibility

- **No silent floors, clamps or fix-ups.** `rho.max(1e-12)` hides a bug. It makes a failing test
  pass while the physics is wrong, which is one reason why `f64::max` and `f64::clamp` are
  banned. A bound that the scheme needs goes through `kernels::math::min` and `max`, which assert
  finite arguments. `[clippy:disallowed_methods]` A positivity-preserving limiter or a floor that
  is part of the scheme must:
  - be a named, documented component in the plan;
  - be configured explicitly (see *Pass options explicitly at the call site* above);
  - **count every activation** and report the count per step.

  An unexpected activation count is a test failure. `[tidy:magic-tolerance]` `[review]`
  `[planned:floor-activation-count]`
- **A wave speed must bound the true maximum eigenvalue.** A time-step controller that
  underestimates it is a stability bug even when the tests pass. Assert the bound.
  `[reference:wave-speed-bound]`

### Ghost cells and buffer bleeds

- **Every ghost cell is written before it is read, every step.** In `dev`, `test` and
  `release-checked` builds, fill new and scratch buffers with NaN, so that reading a cell that was
  never written trips the finite-state assertion. This is nami's version of TigerStyle's "buffer
  bleed" rule: an under-filled buffer is a silent wrong answer, and it can also break determinism.
  In those builds `Solver::stage` also sets every ghost cell of the state to NaN before it fills
  any, and the test `a_ghost_fill_left_out_stops_the_stage` shows that a stage which leaves out the
  fill of one face stops at an assertion on the state.
- **Each boundary-condition type has its own reference.** In the literature, boundary conditions were
  where agents were weakest (ADR-0007). `[reference:periodic]`
  `[reference:translation-invariance]` `[reference:outflow]`

## Performance

> "The lack of back-of-the-envelope performance sketches is the root of all evil." — Rivacindela
> Hudsoni

- **Think about performance during design,** when the 1000× wins are available and nothing can yet
  be measured or profiled.
- **Sketch on the back of an envelope** against the four resources (network, disk, memory, CPU) and
  their two characteristics (bandwidth, latency).
  - Finite-volume updates are usually **memory-bandwidth bound**. Estimate the bytes moved and the
    flops per cell update before writing a kernel, and put the estimate in the plan.
  - Optimise the slowest resource first, after weighting by how often it is used.
- **Separate the control plane from the data plane.**
  - The control plane is the time loop, time-step control, boundary setup, I/O and diagnostics. It
    is assertion-dense.
  - The data plane is the row kernels. Its assertions are batched per row and per step.

  This separation is what makes heavy assertion safety cheap.
- **Batch.** Give the CPU large, predictable chunks of work. The CPU should be a sprinter in the
  100 m, not zig-zagging between lanes.
- **Be explicit. Minimise dependence on the compiler doing the right thing for you.** Assert slice
  lengths so that bounds checks disappear. Choose schemes outside the loop. Use fixed-lane
  reductions.
- **Performance is measured in instruction counts** (Gungraun) rather than wall-clock time on shared
  runners. Performance regressions are reviewed by a human. Never trade a style rule for a
  micro-optimisation without an ADR. `[review]`

## Developer experience

> "There are only two hard things in Computer Science: cache invalidation, naming things, and
> off-by-one errors." — Phil Karlton

### Naming

- **Get the nouns and verbs just right.** Good names capture what a thing is or does and show that
  you understand the domain. `[review]`
- **Follow Rust conventions:**
  - `snake_case` for functions, variables, modules and files;
  - `UpperCamelCase` for types and traits;
  - `SCREAMING_SNAKE_CASE` for constants.

  `[compiler]`
- **Acronyms are written as words: `HllcSolver`, `MhdState`, not `HLLCSolver`.** This deviates
  from TigerStyle (`VSRState`). We follow Rust's convention because the toolchain checks it and
  every Rust reader expects it. `[clippy:upper_case_acronyms]`
- **Do not abbreviate,** with one exception for numerical code: **the standard symbols of the
  referenced equations** (`rho`, `u`, `p`, `e`, `c` for sound speed, `q` for a state vector, `f` for
  a flux). Use them only where the function cites the equations they come from.
  Everything else is written out: `wave_speed_max`, not `smax`; `index`, not `idx`. No other name
  but a generic parameter is shorter than three characters, and none contains `tmp`, `temp`,
  `val`, `idx`, `buf`, `ctx`, `cfg`, `src`, `dst`, `cnt`, `res`, `ret`, `data`, `info` or `ptr`
  as a word or its plural. A short or abbreviated name that a trait chose for an
  implementation's methods, their parameters or its associated items is exempt where the
  implementation may not rename it (`renamed_function_params`), such as `f` in `fmt` and `ptr`
  in `GlobalAlloc`; syn's `Visit` and the conversions `From`, `TryFrom` and `FromStr` leave
  their parameters' names to the code (ADR-20261202-2241). A trait implementation's parameter
  may keep the name the trait chose, such as `buf` in `io::Write::write`; the code's own names
  follow this rule (ADR-20261204-1501). Scripts use long flags (`--force`, not `-f`).
  `[clippy:min_ident_chars]` `[clippy:disallowed_names]` `[review]`
- **Put units and qualifiers last,** ordered by descending significance:
  - `wave_speed_max`, `dt_max`, `density_floor`, `time_end_s`, `cells_interior_count`;
  - not `max_wave_speed`.

  Related names then line up and group together. `[review]`
- **Give related names the same length where possible,** so that related expressions line up.
  Use suffix pairs such as `rho_l`/`rho_r`, and prefer `source`/`target` over `src`/`dest`.
  `[review]`
- **Prefix helpers with their caller's name** to show the call history: `fill_ghosts()` and
  `fill_ghosts_reflecting()`. `[review]`
- **Callbacks and closures go last** in a parameter list, because they are also invoked last.
  `[review]`
- **Order items for the top-down reader:**
  - Module docs, then the main public items, then their helpers.
  - Inside a type: fields first, then associated types and constants, then methods.

  `[review]`
- **Import names; do not write paths inline.** Outside `use`, a path that starts at a crate
  (`std::`, `crate::`) has at most two segments. Import the item, or its module where the
  item's name alone is ambiguous, and write `fs::read` or `io::Error`, not `std::fs::read`.
  (ADR-0033) `[clippy:absolute_paths]`
- **Do not overload names.** For example, "flux" means the numerical flux at a face, while the
  physical flux function is `flux_physical`. Pick one meaning per word and record it in
  `docs/glossary.md`. `[tidy:glossary]` `[review]`
- **Prefer nouns that work in prose,** such as `solver.pencil` over `solver.sweeping`. `[review]`
- **Make arguments impossible to mix up.**
  - A function with two or more parameters of the same type that could be swapped (two `f64`
    lengths, two `u32` counts) takes newtypes or a parameter struct instead.
    `[dylint:nami_same_type_params]` `[review]`
  - Symmetric functions such as `minmod(a, b)` are exempt.
  - A function takes at most four parameters, `self` included. Beyond that, the parameters
    that travel together become a struct whose fields name them at the call site. (ADR-0033)
    `[clippy:too_many_arguments]`
  - A trait method's implementation keeps the trait's parameter names, so that a name means the
    same at every implementation, even where the trait abbreviates (`f` in `fmt`, `ptr` in
    `GlobalAlloc`). The exceptions are `From`, `TryFrom` and `FromStr`, and syn's visitor,
    whose parameters are all named `i`, which Naming does not allow.
    (ADR-0033, ADR-20261202-2241) `[clippy:renamed_function_params]`

### Comments, docs and commits

- **Say why.** Code alone is not documentation. Comments explain why the code is the way it is, and
  in numerical code they cite their sources. `[review]`
- **Say how.** Every test starts with a comment stating its goal and method. For reference tests this
  includes the tier (ADR-0007), the expected order of accuracy and its source. `[tidy:test-goal]`
  `[tidy:tier-tag]`
- **Every item has a doc comment that says what its name and type do not.** Private items and
  fields are included, and test code is exempt. "Its title." on `title` adds nothing; say where
  the value comes from, what it means or who reads it. Doc comments put identifiers and formulas
  in backticks (`doc_markdown`). (ADR-0033) `[rustc:missing_docs]`
  `[clippy:missing_docs_in_private_items]` `[clippy:pedantic]` `[review]`
- **A doc comment says what the item is for, in one short sentence first.** The detail follows
  after a blank line. (ADR-0033) `[clippy:too_long_first_doc_paragraph]` `[review]`
- **Comments are sentences,** with a capital letter and a full stop, or a colon if something follows.
  End-of-line comments can be phrases. `[review]`
- **Comments describe the code as it is, not how it got there.** A review round, an issue or pull
  request number, or an earlier version ("used to", "no longer") goes in the commit message, where
  `git blame` finds it. A reason that outlives the change cites an ADR, and open work is a task.
  Agents act on what comments say: a reference to a closed issue sends them after work that is
  done. `[tidy:comment-history]` `[review]`
- **A comment is part of the change.** Whoever changes code makes the comments and doc comments on
  it true again. A wrong comment is a bug: it misleads more than a missing one. `[review]`
- **Commit messages are descriptive and say why.** A PR description is not stored in git and does
  not show in `git blame`, so it is no substitute for a commit message. `[review]`
- **A Markdown document has exactly one H1, its title, on its first line.** (ADR-0033)
  `[tidy:markdown-title]`

### Cache invalidation

- **Do not duplicate state or keep aliases of it.** Derived quantities (primitive variables from
  conserved ones, wave speeds) are recomputed or explicitly refreshed at a single point in the step.
  They are never cached in two places. `[review]`
- **Pass small `Copy` states (`[f64; NVAR]`) by value and anything large by reference.** The
  thresholds are those of `large_types_passed_by_value` and `trivially_copy_pass_by_ref`.
  `[clippy:pedantic]`
- **Compute or check values close to where they are used.** A gap in time or space between the
  check and the use is where bugs live. For example, assert the CFL condition in the step that
  uses the time step, not three calls earlier. `[review]`
- **Prefer simpler return types:** `()` over `bool`, `bool` over `u32`, `u32` over `Option<u32>`, and
  `Option<u32>` over `Result<u32, E>`. Each step up adds branches at every call site, and those
  branches spread through the call chain. `[review]`

### Off-by-one errors

- **Indices, counts and sizes are distinct types** (ADR-0002). An index plus one is a count, and a
  count times a unit is a size. Encode the difference in the type, or at least in the name.
  `[review]`
- **Interior and ghost ranges come from helpers, never from arithmetic in the caller.** Per
  dimension, a block has `GHOST_LAYERS + interior + GHOST_LAYERS` cells and `interior + 1`
  interior faces. Write these relations once and assert them at compile time where possible.
  `[review]`
- **Show your intent in integer division.** No `/` or `%` on integers: call the function that
  names the rounding. Counts use `base`'s `div_exact`, which asserts a zero remainder, or
  `div_ceil`; tooling uses `div_euclid`, `rem_euclid`, `div_ceil` or `is_multiple_of`.
  (ADR-0033) `[clippy:integer_division_remainder_used]`

### Style by the numbers

- **Run `cargo xtask fmt`.** Indentation is 4 spaces, the formatter's default. `[fmt]`
- **Lines are at most 100 columns, without exception.** That is two copies of the code side by side
  on one screen. `[fmt]`
- **A function's body has at most 60 lines of code,** without blank lines and comments.
  `[clippy:too_many_lines]`

**The examples are code.** Every code block in this file is Rust that would pass the gate as a file
of a nami crate. A copy of real code is marked `rust excerpt=<path>`, with the path of a compiled
file under `crates/`. `[review]`

### Dependencies

- **Runtime dependencies are `libm` and nothing else.** Dev and tooling crates are allow-listed, and
  anything new requires an ADR (ADR-0001). Every dependency is a supply-chain, safety and
  performance risk, and for foundational code those costs compound. `[tidy:runtime-dependency]`
  `[deny]`
- **No `patch` or `replace` table in the workspace manifest.** An override swaps a dependency's
  source code while its name and version stay the same, so it would replace `libm` unnoticed.
  `[tidy:dependency-override]`

### Tooling

- **A small, standard toolbox beats a cabinet of specialist instruments.**
  - Our primary tool is Rust, so project scripts are `cargo xtask` subcommands, not shell scripts.
    That makes them portable, typed and testable.
  - The only planned exceptions are the offline Python reference generators (ADR-0007).

  `[review]`
- **No build compiles in a path of the tree that built it.** The manifest directory, the target
  directory and a test binary's location, read at compile time, name the checkout of the first
  build, and a caching compiler wrapper hands that build to every other worktree, which then
  checks or runs the wrong tree. Read such a variable at run time, or, in `xtask`, search up
  from the current directory (`xtask::workspace_root_of`). Include data files by a path
  relative to the source, and never include code: code lives in modules (ADR-20261202-1021,
  point 6). For example, write `std::env::var_os("CARGO_BIN_EXE_xtask")`, not
  `env!("CARGO_BIN_EXE_xtask")`. The one exception is `env!("OUT_DIR")`, for data that a build
  script writes for the same build and that `include_str!` or `include_bytes!` reads; code is
  never included, generated or not. `[tidy:compile-time-path]`
- **The tree holds only what it needs:** no stray binary, build output or data dump. Only the
  scripts that are run directly are executable. `[tidy:executable]` `[review]`
- **Text is plain.** No tab, no carriage return, no trailing whitespace, and a newline at the
  end, so that a diff shows only real changes. `[fmt]` `[review]`
- **Every Rust file is compiled.** A `.rs` file lies in a package and is a crate root that Cargo
  finds or is declared with `mod`. Rust ignores any other file without a word, so its tests never
  run (ADR-20261202-1021). `[tidy:orphan-module]`

> "The right tool for the job is often the tool you are already using — adding new tools has a
> higher cost than many people appreciate." — John Carmack

## The last stage

Keep trying things out, keep the references honest, and remember the point of all this: a small,
fast solver whose answers you can trust.
