# Plan: outputs and the ndf container

## Goal

Build what ADR-20261217-0001 and ADR-20261217-0003 decide, in `crates/` and `tools/`:

- the crate `ndf`, which writes and reads a `.ndf` output and which the solver, the viewer and
  later the remote server all use;
- named outputs in the configuration, `[output.<name>]` with a kind and an interval, and the
  run's directory in `run.directory`;
- checkpoints written as `.ndf`, with no ghost cells, and restart from them;
- the `scalars` output, which replaces the diagnostics file and keeps its line format;
- the outputs extension point's interface (ADR-0037, point 2) and its first reduction, `cast`;
- the numpy-only reader in `tools/` (ADR-0041, as ADR-20261217-0001 amends it).

The viewer's plan, `docs/exec-plans/active/viewer/plan.md`, reads what this plan writes.

**Out of scope:**

- one data file per node with several nodes, and the setting that lowers the count: one node
  writes one file until M7 (ADR-20261217-0001, point 4);
- restart onto another decomposition: the test from 2 ranks onto 3 comes with M7 (point 8);
- slices, projections and compression;
- the XDMF sidecar (ADR-0041).

## Order

- **M0b keeps priority.** No M0b task waits for this plan.
- **`rustdoc-gate` (strict-rust) owns all of `crates/`,** so every task here that touches
  `crates/` waits for it. `rustdoc-gate` itself waits for `m0b-select` and `m0b-no-alloc`, so
  this plan starts after M0b's solver work.
- **`ndf-crate` waits for `viewer-scaffold`** (viewer plan) only because both edit
  `MODULE.bazel`, `MODULE.bazel.lock`, `Cargo.lock` and `xtask/tests/crate_graph.rs`. The
  scaffold has no dependency and can merge long before `rustdoc-gate`, so this costs nothing.
- **`outputs-checkpoint` waits for `determinism-matrix`** (strict-rust), which owns
  `xtask/src/determinism.rs`, and for `m0b-select` and `m0b-no-alloc`, which own
  `crates/solver/src/cli.rs` and the solver's tests.
- `ndf-numpy-reader` and `outputs-checkpoint` may run at the same time: one owns `tools/ndf` and
  one test file, the other `crates/ndf/src` and the solver.

```
rustdoc-gate ─┐
viewer-scaffold ┴─ ndf-crate ── ndf-container ─┬─ outputs-checkpoint ── outputs-cast
                                               └─ ndf-numpy-reader
determinism-matrix, m0b-select, m0b-no-alloc ──── outputs-checkpoint
```

**Protected tasks:** `ndf-crate` (manifests, the lockfile, `MODULE.bazel`, `xtask/`),
`outputs-checkpoint` (`xtask/src/determinism.rs`) and `ndf-numpy-reader` (`tools/`). The other
two merge on review alone. **No task is `changes-results`:** the determinism hashes of
`crates/solver/determinism.txt` cover the interior cells and the diagnostics file's bytes, and
neither changes (ADR-20261217-0001, Enforcement). No task owns `determinism.txt`; a PR that
changes it has a bug.

`ndf-crate` and `outputs-checkpoint` both wait for the code owner and share
`crates/solver/src/config.rs`. They stay two tasks: together they are too large to read in one
sitting.

## Rules for every task

- `ndf` depends on `base` at most, and on nothing else (ADR-20261217-0002, point 1: the apps
  reach `base` alone through it). It is `std`: it does file I/O. It is not a kernel crate, so
  `debug_assert!` is not for it (ADR-0004).
- No allocation after init (ADR-0003) holds for the solver's writers. The solver sizes every
  buffer an output needs at init from the layout, as it does today. `ndf`'s reader may allocate:
  only readers outside the time loop use it.
- Every key, section and kind names in the code where it is read (ADR-20261217-0001, Review).
- Floats in the index and in scalars are written in the shortest form that reads back to the
  same bits, with the formatter the diagnostics use today.

## Tasks

### ndf-crate

Create `crates/ndf` and move nami's TOML-subset reader into it, so that the solver's
configuration and every `.ndf` index are read by one parser.

- `ndf::toml` holds the lexer and parser of the subset (`crates/solver/src/config.rs` today):
  tables and dotted keys, strings, integers, floats and booleans, with the line of each value.
  It returns a document of keys in file order with their values and lines, and validates
  nothing against a schema.
- `solver::config` keeps the schema (`Key`, `Kind`), the strict checks (an unknown key, a
  missing key, a wrong type, each naming the file, the line and the fix), `--set` and
  `to_toml`. It calls `ndf::toml` to parse. Its existing tests keep passing unchanged: the move
  changes no behaviour.
- A lenient reader, which the index needs, reads the same document and ignores the keys it does
  not ask for (ADR-20261217-0001, point 6). `unknown_keys_are_kept_for_a_lenient_reader` tests
  that the document holds them.
- `crates/ndf/Cargo.toml`, `crates/ndf/BUILD.bazel`, `Cargo.lock`, and `MODULE.bazel`'s
  `WORKSPACE_MANIFESTS` (and its lock) gain the crate. `solver` gains `ndf` as a dependency, and
  so does `apps/viewer-core` (manifest and BUILD file), which ADR-20261217-0002, point 1, allows.
- `xtask/tests/crate_graph.rs` gains `ndf_depends_only_on_base`, in the shape of
  `reference_depends_only_on_base`.
- `crates/ndf/src/lib.rs` declares the modules that `ndf-container` fills: `index`, `blocks`,
  `write`, `read` and `listing`, each with its module doc.

Protected: every file above but `crates/ndf/src` and `crates/solver/src/config.rs`. List them
in the PR.

### ndf-container

The writer and reader of ADR-20261217-0003, in `crates/ndf/src`, tested in
`crates/ndf/tests/container.rs`.

- **`index`:** the typed index of point 2, version 1.0: `[format]`, `[output]`, `[problem]` and
  `[problem.parameters]` (keys and values as the configuration spells them), `[mesh]`,
  `[variable.<name>]`, `[blocks]`, `[files]`, `[build]` and `[requires]`. Writing it
  formats it in the subset; reading it uses `ndf::toml` leniently. An empty `[requires]` is
  never written.
- **`blocks`:** the magic `NDFBLOCK` and the 32-byte records of point 3, little-endian, read
  with `record_bytes` as the stride so that bytes after 31 are skipped.
- **`write`:** a layout (blocks in Morton order, their variables, centrings and types, the count
  of data files) computes every record's file and offset before anything is written (point 5).
  Then the steps of point 6: create `NNNNNN.ndf.partial/`, write the data files with
  `FileExt::write_at` in any order, then `blocks`, `configuration.toml` (the bytes it is given)
  and `index.toml`, sync every file, and rename the directory over an earlier one of that name.
  The writer takes caller-owned buffers, so the solver can call it without allocating after
  init; `ndf-container` adds that test only for the writer's own part.
- **`read`:** every check of point 7, each an error that names the file and the fix ("write the
  output again"); another major version and an unknown `[requires]` feature are refused by
  name. A reader of one variable of one block makes one read.
- **`listing`:** the finished outputs `<run>/<name>/NNNNNN.ndf/` of a run in number order,
  without `.partial` directories (ADR-20261217-0001, point 7), and the scalars files
  `<run>/<name>.jsonl`.

The acceptance tests are those of ADR-20261217-0003's Enforcement and of points 3, 5, 6 and 7
of ADR-20261217-0001 that need no solver. Morton keys come from ADR-0038; one block at level 0
has key 0.

### outputs-checkpoint

The solver writes its outputs through `ndf`, and the old format goes. One PR, because every part
edits `cli.rs`, `output.rs` and `restart.rs`, and the determinism reader must follow in the same
PR.

- **Configuration.** `[run]` gains `run.directory`, which replaces `output.directory`.
  `[output.<name>]` tables replace `output.time_interval` and `[diagnostics]`. Each names its
  `kind` and its interval, with no defaults (ADR-20261217-0001, point 1): `checkpoint` with
  `time_interval`, as outputs are timed today; `scalars` with `step_interval`, as diagnostics
  are today. An unknown kind is refused with the allowed ones. `solver::config`'s schema gains
  a key pattern for a table whose name the user chooses; the name is a bare key that is also a
  safe directory name.
- **Checkpoints.** Each output time is `<run>/<name>/NNNNNN.ndf/`, six digits, the output's own
  counter from 0. Init refuses a run whose end time and interval would write more than 999,999
  times of one output, naming the interval to raise (point 2). The data are interior cells
  only. The index records the problem's definition (point 5): `Problem` gains the name the
  problem crate declares, and its schema says which of its keys are physics, so that
  `[problem.parameters]` holds the problem's, the system's and the boundaries' keys and not the
  numerics'. The example's pulse edges, constants today, become keys `advection.pulse_start` and
  `advection.pulse_end`, so that the definition is complete and a producer can reproduce it.
- **Restart** reads a `.ndf` checkpoint: `restart <run>/<name>/NNNNNN.ndf`. It refuses another
  major version and compares builds as ADR-0041, point 7, says. It fills the ghost cells from
  the interior before the first stage, as the solver already does at every stage. The bitwise
  restart test runs on the new container.
- **Scalars.** `solver::diagnostics` becomes `solver::scalars`. The line format stays byte for
  byte (ADR-20261217-0003, point 8); the file is `<run>/<name>.jsonl`.
- **The old format goes:** `output-NNNNN.nami`, `format_version`, the header and the ghost
  cells in the file. `RESULTS_VERSION` does not change.
- **`xtask/src/determinism.rs`** reads `.ndf` checkpoints from the bytes ADR-20261217-0003
  documents, with its own small reader as today, so that xtask links no nami crate and the
  hash does not trust the writer's own reader. It hashes the
  scalars file where it hashed the diagnostics file. The canonical configurations change to the
  new tables. The hashes in `crates/solver/determinism.txt` stay as they are; CI's comparison
  proves it.
- `docs/ARCHITECTURE.md` § 6.1 changes `restart <checkpoint>` to name the directory.

Protected: `xtask/src/determinism.rs`. Not `changes-results`.

### outputs-cast

The outputs extension point's interface (ADR-0037, point 2: "the interface for user-defined
outputs comes with the first plan that needs one") and the kind `cast`.

- A technical ADR in `docs/decisions/` fixes the interface: an output kind declares its
  configuration keys, its variables (name, centring, component, type) and the size of each
  block's record, all at init; at an output time it fills caller-owned buffers from the state.
  `checkpoint` becomes the first implementation, `cast` the second. A problem crate adds its own
  kind statically, as other extension points compose (ADR-0037).
- **`cast`:** `variables` (the stored variables, by name, in the subset's string form, since it
  has no arrays: a comma-separated list) and `precision` (`f32` or `f64`). The index records
  `kind = "cast"` and `precision`. A value outside `f32`'s finite range fails the run with an
  error naming the variable, the cell and the fix, rather than writing an infinity
  (ADR-20261217-0001, point 1).
- A test problem in `crates/solver/tests/outputs.rs` adds its own kind, to prove the interface
  is open.

### ndf-numpy-reader

`tools/ndf/ndf.py`, a reader that needs only numpy (ADR-0041): it reads the index with a small
parser of the subset, checks what ADR-20261217-0003, point 7, checks, and returns each block's
variables as arrays, with the block's position from its key, level and `[mesh]`.

- ADR-0001 says that building or testing nami never needs Python. So nami's test,
  `the_committed_fixture_is_what_ndf_writes`, writes a small output with `ndf` (two blocks, two
  data files, a face-centred variable, an unknown key and an unknown section) and checks that
  it equals the fixture committed under `tools/ndf/fixtures/`. The Python test reads that
  fixture and is run in `tools/`'s `uv` environment, as the other Python tools are.
- **Open question for the maintainer:** whether a CI job runs the Python test, which would
  need Python on a runner. Until it is decided, the PR records the Python test's output. The
  task's claim waits for that answer.

Protected: `tools/`.
