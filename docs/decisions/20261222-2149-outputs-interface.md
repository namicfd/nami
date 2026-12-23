# ADR-20261222-2149: The interface of the outputs extension point

- Date: 2026-12-22
- Deciders: maintainer
- Summary: An output kind that writes fields implements `solver::output::FieldOutput`: at init it
  reads its keys and says which variables it writes, and at an output time it fills the writer's
  buffers from the state. A problem adds kinds with a `Declaration` in its schema and
  `Problem::own_outputs`.

## Context

Outputs are an extension point (ADR-0035), whose interface ADR-0037, point 2, leaves to "the
first plan that needs one". ADR-20261217-0001, point 1, makes that the `outputs` plan: besides
`checkpoint` it asks for reductions of the state, `cast` first, and lets a problem crate add its own
kinds, for example to store a derived field. What the interface has to fit:

- **The container** (ADR-20261217-0003). An index, then each block's variables at offsets known
  before anything is written. A record's length is exactly the sum of its variables' sizes.
- **No allocation after init** (ADR-0003), and no `dyn` and no function pointers outside `xtask`
  (tidy's `kernel-indirection`).
- **The configuration** is strict and has no defaults (ADR-0041, point 3), and a refused kind or
  value names the allowed ones (ADR-20261217-0001, Enforcement). `Config::parse` knows a problem by its schema alone.
- **Most problems add no kind.** Every problem crate and test implements `Problem`.

## Decision

1. **The interface is the trait `FieldOutput`,** in `crates/solver/src/output.rs`, for a kind that
   writes fields of the state in a `.ndf` directory. It has two methods:
   - `init(request) -> Result<(Self, Fields), String>`, once per output, at init. The request
     holds the output's name, its kind with the values of its keys, the run's configuration, and
     the state's mesh and variables. `Fields` says what the output writes: its variables (name,
     centring, component and type, as `ndf::index::Variable`) and its own keys of the index's
     `[output]`. All of the kind's allocation happens here.
   - `fill(slot, gather) -> Result<(), String>`, once per variable of each block at an output time.
     The slot is the caller's buffer, in the variable's declared type. `gather` copies the interior
     cells of one variable of one block of the state into a slice, so a kind may read several
     variables to derive one.

   An error is one line that names the key or the value and the fix. One from `init` refuses the
   configuration, in `check` too. One from `fill` ends the run, and the output time stays
   unwritten.
2. **The size of a block's record is not declared apart.** It follows from the variables and the
   mesh, and the writer computes it at init. A second statement of it could only disagree.
3. **`FieldWriter` writes every kind.** It owns the container's writer and one buffer per stored
   type, as large as the largest variable, all allocated at init. It sets a buffer to NaN before
   each `fill`, so a value that a kind leaves unset stops the run at the container's assertion that
   every value is finite.
4. **`checkpoint` and `cast` implement the interface.** `scalars` does not: it writes lines every n
   steps, not fields at output times. The kinds other than `checkpoint` and `scalars` are the
   *reductions*, and each takes a `time_interval`. A run shortens its steps to reach their output
   times, as it does for checkpoints. At a time of both, checkpoints are written first, so that a
   reduction that refuses a value loses no checkpoint.
5. **A kind's keys are a `Declaration`:** its name, and each key with its type and meaning. The
   parser refuses a missing key, an unknown one and a wrong type; the kind checks ranges in `init`.
   A problem lists its own declarations in the key of the outputs in its schema,
   `solver::cli::key_outputs(&[..])`, so `Config::parse` checks them, and its errors list them
   beside nami's.
6. **A problem adds its kinds statically,** by overriding `Problem::own_outputs`, whose body hands
   over one type that implements `FieldOutput`. Its provided body hands over `NoOwn`, a type
   without values. Several kinds are an `enum` with a variant each, as
   `solver::reduction::AnyReduction` composes `cast` with the problem's type.
7. **The kind `cast`** takes `variables`, names of the state's variables separated by commas and
   stored in that order, and `precision`, `"f32"` or `"f64"`, and records `precision` in the index.
   - The cast to `f32` rounds to nearest, ties to even. It adds no flush and no floor, so a value of
     magnitude at most 2⁻¹⁵⁰ becomes a zero of its sign and a larger one keeps its nearest `f32`
     (ADR-20261217-0001, point 1).
   - Every value of magnitude above `f32::MAX` is refused, with an error that names the variable,
     the cell and the fix. That includes the values just above it that round to `f32::MAX`: they
     are outside `f32`'s range too, and storing them as its largest value would be a clamp.
8. **A restart may change a reduction's own keys** with `--set`, but not its kind or its
   `time_interval`. The keys change what is written, not what is computed, so the run's bits stay
   those of the run it goes on from (ADR-0041, point 8). Without this, a run that a cast to `f32`
   stopped could not go on from its last checkpoint with the fix that the error names.

The version of the container does not change: `[output]` holds a kind's own keys already.

## Enforcement

- The compiler: the type that `own_outputs` hands over implements both methods.
- Tests in `crates/solver/tests/outputs.rs`: the variables and types that a cast stores, a value
  beyond `f32`'s range, the rounding near zero, a cast to `f64` against the checkpoint bit for
  bit, and a problem's own kind written beside nami's.
- `writing_a_checkpoint_over_an_existing_number_after_init_does_not_allocate` and
  `writing_a_cast_after_init_does_not_allocate` run `FieldWriter::write` under the allocation
  guard. A problem's own `fill` is not run under it: review checks that it does not allocate.
- Assertions: at `Config::parse`, that a declared kind has a name of its own and that its keys are
  not nami's; at init, that the output writes a variable; at a write, that every value is set.
- A schema that declares a kind which `own_outputs` does not write panics when a configuration first
  uses the kind, not earlier. The problem's own test of its kind finds it.
- Review: a kind says where each of its index's keys is read (ADR-20261217-0001).

## Consequences

- `CheckpointWriter` becomes `FieldWriter<Checkpoint>`. Checkpoints stay the same, bit for bit.
- A kind sees the state one variable of one block at a time, as interior cells. A slice or a
  projection that writes fewer cells than a block, or joins blocks, needs more than this: the
  container has no shape for it yet either. A face-centred state variable needs its own `gather`,
  with the first system that has one.
- A cast to `f32` holds one more buffer, of one variable of one block.
- An unwritten output time leaves its `NNNNNN.ndf.partial` behind, which readers skip and the next
  write of the number removes.
- A checkpoint and a reduction at the same time are written one after the other, and a restart
  from that checkpoint writes no output at its own time (`crates/solver/src/restart.rs`). So the
  reduction's output time that stopped a run stays missing, unless the restart starts from an
  earlier checkpoint.

## Alternatives considered

- **An associated type of `Problem` for its kinds.** Rejected. Rust has no default for one, so every
  problem would name the empty type.
- **Entry points of the command line that take the kinds,** such as `cli::main_with::<Kinds, _>`.
  Rejected. Each of the entry points for one problem and for several combinations would need a
  second form, and the kinds would be the binary's choice and not the problem's.
- **Trait objects.** Rejected. They need `dyn`, which tidy bans, and the other extension points are
  composed statically (ADR-0037).
- **Tuples of kinds,** as source terms compose. Rejected for now. One implementation per length is
  more code than the `enum` that a problem with several kinds writes, and no problem has two.
- **A kind that writes to the container itself.** Rejected. Each kind would repeat the loop over
  blocks and its buffers, and could leave a variable out.
- **Refusing only what rounds to infinity.** Rejected. The refused range would then end between two
  `f64` values that no reader knows, where `f32::MAX` is the type's own limit.
- **An own rounding routine,** to avoid the one `as` cast. Rejected. It is more code to get wrong
  than the conversion that IEEE 754 defines (the `outputs` plan).

## Evidence

- ADR-0037, ADR-20261217-0001 and ADR-20261217-0003.
- Rust's reference on numeric casts: `f64` to `f32` rounds to nearest, ties to even, and overflows
  to an infinity ([Type cast expressions](https://doc.rust-lang.org/reference/expressions/operator-expr.html#numeric-cast)).
- The `outputs` plan, `docs/exec-plans/active/outputs/plan.md`, section `outputs-cast`.
