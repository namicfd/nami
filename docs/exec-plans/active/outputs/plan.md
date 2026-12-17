# Plan: outputs and the ndf container

## Goal

Build what ADR-20261217-0001 and ADR-20261217-0003 decide, mainly in `crates/`:

- the crate `ndf`, which writes and reads a `.ndf` output and which the solver, the viewer and
  later the remote server all use;
- named outputs in the configuration, `[output.<name>]` with a kind and an interval, and the
  run's directory in `run.directory`;
- checkpoints written as `.ndf`, with no ghost cells, and restart from them;
- the `scalars` output, which replaces the diagnostics file and keeps its line format;
- the outputs extension point's interface (ADR-0037, point 2) and its first reduction, `cast`.

The viewer's plan, `docs/exec-plans/active/viewer/plan.md`, reads what this plan writes.
ADR-0041's numpy reader comes later as its own task, when someone needs Python access.

**Out of scope:**

- one data file per node with several nodes, and the setting that lowers the count: one node
  writes one file until M7 (ADR-20261217-0001, point 4);
- restart onto another decomposition: the test from 2 ranks onto 3 comes with M7 (point 8);
- slices, projections and compression;
- the XDMF sidecar (ADR-0041).

## Order

- **The viewer runs next to M1, and M1 never waits for the viewer** (Dave's 12-17 rulings).
  `ndf-crate`, `test-binaries` and `ndf-container`, which the viewer's profile view reads
  through, wait neither for `rustdoc-gate` nor for an M1 task: the first two start at once, and
  `ndf-container` follows them.
- **`outputs-checkpoint` comes before M1's `m1-example`,** so that M1's runs are written as
  `.ndf`, and show in the profile view, during M1: the example `burgers` writes them from its
  first run. `outputs-checkpoint` waits for `m1-signed-speeds` and `m1-combinations` (plan
  `m1-burgers`), which own `crates/solver/tests/restart.rs` and `crates/solver/src/problem.rs`,
  and `m1-example`, which owns `crates/solver/src/lib.rs`, waits for it. The ruling accepts
  that serialisation. So `m1-example` waits for `ndf-crate`, `test-binaries` and
  `ndf-container` too, and for the approvals they need, but for no viewer task.
  `outputs-cast` shares `crates/solver/src` with `m1-example` and comes after it, so M1 still
  goes first.
- **`rustdoc-gate` (strict-rust) comes after this whole plan,** and after M1 and the viewer's
  chain up to `profile-view`. It owns all of `crates/` and `xtask/src/tidy/workspace.rs`, so it
  waits for every task here, through `outputs-cast`, and fixes its checks' firings in
  `crates/ndf` and in the solver's new code. Until 12-17 this plan waited for it. No task of
  this plan or of M1 waits for it.
- **`ndf-crate` and M1 share no file.** `ndf-crate` owns `crates/solver/src/config.rs`,
  `crates/solver/Cargo.toml` and `crates/solver/BUILD.bazel`. No open M1 or M0b task owns any
  of them, and on 12-17 neither `m0b-select`, merged as #960, nor the pushed branch of
  `m1-signed-speeds` touched any of them. The ruling orders them by whichever is ready first:
  `ndf-crate` is ready at once, so it goes first and needs no dependency. An M1 task that
  finds it must edit one of those files before `ndf-crate` merges depends on `ndf-crate`,
  which depends on nothing, so the edge makes no cycle.
- **No task here waits for a viewer task,** directly or through another task. `ndf-crate` and
  `viewer-scaffold` both edit `Cargo.lock`, `MODULE.bazel` and its lock, the root
  `BUILD.bazel`, `xtask/tests/crate_graph.rs`, `.github/CODEOWNERS` and
  `xtask/src/pull_request.rs`, so one must wait for the other. The scaffold waits, so that no
  task of this plan or of M1 waits on the viewer's policy approvals (the ADRs of
  `viewer-scaffold` and `viewer-headless`); it then adds `ndf` to `viewer-core` itself.
  `ndf-crate` touches no app, and it adds `ndf`'s `CODEOWNERS` line and its test, so
  `ndf-container` edits neither `.github/CODEOWNERS` nor `xtask/src/pull_request.rs`.
- **`ndf-container` and `profile-view` (viewer plan) wait for `test-binaries`,** since they
  commit the files it allows.
- **`outputs-checkpoint` waits for `determinism-matrix`** (strict-rust), which owns
  `xtask/src/determinism.rs`, and for `m0b-select` and `m0b-no-alloc`, which own
  `crates/solver/src/cli.rs` and the solver's tests.
- `outputs-checkpoint` does not change `ndf`: it uses the API that `ndf-container` leaves, so
  `run-model`, the viewer's reader, does not wait for it and may run beside it.
  `producer-advection` comes after it, through `rustdoc-gate`.

```
ndf-crate ── ndf-container ── outputs-checkpoint ── m1-example ── outputs-cast
test-binaries ─┘
m1-signed-speeds, m1-combinations, determinism-matrix ── outputs-checkpoint
m0b-select, m0b-no-alloc ─────────────────────────────────┘
m1-example, outputs-cast, the viewer's chain up to profile-view ── rustdoc-gate
```

**Protected tasks:** `test-binaries` (a ratchet `edit` in `xtask/`), `ndf-crate` (manifests, the
lockfile, `MODULE.bazel`, `xtask/`, `.github/CODEOWNERS`), `ndf-container` (the code-owned fixture),
`outputs-checkpoint` (`xtask/src/determinism.rs`, `xtask/expect-budget.txt`), and `outputs-cast`
(`xtask/expect-budget.txt`, for the one `as` cast). **No task is `changes-results`:** the
determinism hashes of `crates/solver/determinism.txt` cover the interior cells and the diagnostics
file's bytes, and neither changes (ADR-20261217-0001, Enforcement). No task of this plan owns
`determinism.txt`; a PR of this plan that changes it has a bug.

`ndf-crate` and `outputs-checkpoint` both wait for the code owner and share
`crates/solver/src/config.rs`. They stay two tasks: together they are too large to read in one
sitting.
`ndf-crate` and `ndf-container` share `crates/ndf/src` and `crates/ndf/BUILD.bazel`, but they
stay two tasks as well: the first moves the parser out of `solver` and adds the crate to the
build, a change to manifests and Bazel, and the second is the format itself, which is enough to
read in one sitting.
`outputs-checkpoint` and `outputs-cast` share `crates/solver/src` and `xtask/expect-budget.txt`
and both wait for the code owner, but they stay two tasks too: the checkpoint rewrite must leave
the hashes unchanged, and the cast adds output bits of a new kind, so each is reviewed alone.

## Rules for every task

- `ndf` depends on `base` at most, and on nothing else (ADR-20261217-0002, point 1: the apps
  reach `base` alone through it). It is `std`: it does file I/O. It is not a kernel crate, so
  `debug_assert!` is not for it (ADR-0004).
- No allocation after init (ADR-0003) holds for the solver's writers. The solver sizes every
  buffer an output needs at init from the layout, as it does today. `ndf`'s reader may allocate:
  only readers outside the time loop use it.
- Each new kind, key or section says, in the code or a technical ADR, where it is read
  (ADR-20261217-0001, Review).
- Floats in the index and in scalars are written in the shortest form that reads back to the
  same bits, with the formatter the diagnostics use today.

## Tasks

### ndf-crate

Create `crates/ndf` and move nami's TOML-subset reader into it, so that the solver's
configuration and every `.ndf` index are read by one parser.

- `ndf::toml` holds the lexer and parser of the subset (`crates/solver/src/config.rs` today;
  ADR-20261217-0003, point 9), and the subset stays the same:
  tables and dotted keys, strings, integers, floats and booleans, with the line of each value.
  It returns a document in file order: the table headers with their lines, empty tables
  included, and the keys with their values and lines. `Config::parse` needs the headers: an
  empty `[time.extra]` is refused at its header's line (`an_unknown_key_is_rejected`). It
  validates nothing against a schema.
- `solver::config` keeps the schema (`Key`, `Kind`), the strict checks (an unknown key, a
  missing key, a wrong type, each naming the file, the line and the fix), `--set` and
  `to_toml`. It calls `ndf::toml` to parse. Its existing tests keep passing unchanged: the move
  changes no behaviour.
- A lenient reader, which the index needs, reads the same document and ignores the keys it does
  not ask for (ADR-20261217-0001, point 6). `unknown_keys_are_kept_for_a_lenient_reader` tests
  that the document holds them.
- The parser's own tests: the subset parses (`parses_the_toml_subset`), keys come back in file
  order with their lines, and a value outside the subset (an array, a quoted key, a multi-line
  string) is an error that names its line. The schema's tests, a wrong type among them, stay in
  `solver::config` (`m0-config`'s acceptance tests).
- `crates/ndf/Cargo.toml`, `crates/ndf/BUILD.bazel`, `Cargo.lock`, and `MODULE.bazel`'s
  `WORKSPACE_MANIFESTS` (and its lock) gain the crate, and the root `BUILD.bazel`'s `tooling`
  filegroup, which lists the manifests of the crates and apps, gains `//crates/ndf:Cargo.toml`
  (`viewer-scaffold` adds the apps' there later). `solver` gains `ndf` as a dependency; no app
  does yet.
- `ndf` may allocate, but it uses only the prelude and `std::` paths: tidy's `alloc-free-crate` ban
  refuses `alloc::` outside the crates its `allowed` lists (`xtask/src/tidy/registry.rs`). The ban's
  message says a new crate that may allocate goes in that list; `ndf` departs from it on purpose,
  because adding `crates/ndf` there would take `registry.rs`, which many open tasks own, and the
  stricter rule costs `ndf` nothing. A task that needs `alloc::` in `ndf` adds `crates/ndf` to
  `allowed`. Meanwhile the ban's message misleads in `ndf`; #989 records that known gap.
- **`.github/CODEOWNERS`** gains `/crates/ndf/tests/fixtures/ @cxkoda` now, before the fixture
  exists, and `xtask/src/pull_request.rs`'s `real_codeowners_protects_the_documented_paths`
  gains a path there, so that a lost line fails a test.
- `xtask/tests/crate_graph.rs` gains `ndf_depends_only_on_base`, in the shape of
  `reference_depends_only_on_base`.
- `crates/ndf/src/lib.rs` declares the modules that `ndf-container` fills: `index`, `blocks`,
  `write`, `read` and `listing`, each with its module doc.

- The `gamma::skip` directive budgeted for `crates/solver/src/config.rs` in
  `xtask/expect-budget.txt` sits in `Config::parse`, which stays in `solver` as schema code,
  so the row most likely stays; if the directive moves with the parser, the task moves the row,
  or lowers it, as tidy's budget check asks.

Protected: `crates/ndf/Cargo.toml`, `crates/solver/Cargo.toml`, `.github/CODEOWNERS`,
`xtask/src/pull_request.rs`, `Cargo.lock`, `MODULE.bazel` and its lock, the root `BUILD.bazel`,
`xtask/tests/crate_graph.rs` and `xtask/expect-budget.txt`. The package BUILD files have no code
owner. List them in the PR.

### test-binaries

tidy's `file-kind` and `text-bytes` (`xtask/src/tidy/workspace.rs`) refuse the binary files
two tasks commit: `ndf-container`'s fixture files `blocks` and `data-NNN` under
`crates/ndf/tests/fixtures/`, and `profile-view`'s golden PNGs under `apps/*/tests/golden/`.
This task allows exactly those, as `BRANDING_IMAGES` allows the branding's PNGs: a `.png` under
an app's `tests/golden/` that starts with the PNG signature, and under
`crates/ndf/tests/fixtures/` a `blocks` file that starts with `NDFBLOCK` and a `data-` file
followed by three digits.
`text-bytes` spares the same files. Anything else stays refused.

- Tests in `workspace.rs`: each allowed kind passes, and the same name elsewhere, or without its
  signature, is still refused.
- It is a ratchet `edit` (changed constants and functions in a rule path), so it waits for the
  reviewer app's approval of its head or the code owner's, and its PR lists it under Rule
  changes. It admits named files by path and signature, as `BRANDING_IMAGES` does, and nothing
  else; if its review finds that this loosens a safeguard, the task adds a policy ADR.
- `registry.rs`'s details of the two rules list what they allow. Many open tasks own that
  file, so this task does not; #989 records that the details must name the new files.

### ndf-container

The writer and reader of ADR-20261217-0003, in `crates/ndf/src`, tested in
`crates/ndf/tests/container.rs` and `crates/ndf/tests/fixture.rs`.

- **`index`:** the typed index of point 2, version 1.0: `[format]`, `[output]`, `[problem]` and
  `[problem.parameters]` (keys and values as the configuration spells them), `[mesh]`,
  `[variable.<name>]`, `[blocks]`, `[files]`, `[build]` and `[requires]`. Writing it
  formats it in the subset; reading it uses `ndf::toml` leniently. An empty `[requires]` is
  never written. `[output]` carries a kind's own parameters (such as a cast's `precision`) as
  keys and values that the writer is given, so that a new kind needs no change to `ndf`.
- **`blocks`:** the magic `NDFBLOCK` and the 32-byte records of point 3, little-endian: the
  Morton key (`u64`, whose 5-bit level field holds the level, ADR-0038), the data file (`u64`),
  the offset and the length. Records are read with `record_bytes` as the stride, so bytes after
  31 are skipped. Until refinement every block is at level 0, and one block has key 0.
  `blocks` also encodes and decodes a key, which no crate does yet (`mesh` has no Morton
  code, and no app may depend on it): ADR-0038, point 2's 19 bits per direction, interleaved,
  of the block's lowest corner at the finest level, with x in the lowest bit of each triple,
  above the 5-bit level field. The solver writes its blocks' keys with it, and the viewer
  places blocks with it and `[mesh]`. ADR-0038, point 7, puts the block tree in `mesh`: when
  `mesh` gains Morton keys (M4), its plan moves this encoder to a crate both can depend on,
  such as `base`, so that there is one encoder.
- **`write`:** a layout (blocks in the tree's order, their variables, centrings and types, the
  count of data files) computes every record's file and offset before anything is written
  (point 5). Then the steps of point 6:
  1. remove a `NNNNNN.ndf.partial/` or `NNNNNN.ndf.old/` that a crash left;
  2. create `NNNNNN.ndf.partial/` and write the data files with `FileExt::write_at`, in any
     order;
  3. write `blocks`, `configuration.toml` (the bytes it is given) and `index.toml`, and sync
     every file;
  4. if `NNNNNN.ndf/` exists, rename it to `NNNNNN.ndf.old/`; rename the new directory into
     place; remove the old one.

  **No allocation after init**, as today's writer (`solver::output`, ADR-0003): a writer made
  at init holds every buffer, the index's text and the paths, which stay under the 384 bytes
  that the standard library converts on the stack (`PATH_BYTES_LIMIT`). A write takes
  caller-owned data buffers. It never calls `fs::remove_dir_all`, which allocates: an output
  directory holds only the files the writer names, so a leftover or old directory is removed
  file by file with `fs::remove_file`, then `fs::remove_dir`, and a file it does not name is
  an error that names it.
- **`read`:** every check of point 7, each an error that names the file and the fix ("write the
  output again"): the magic, `record_bytes` of at least 32, the counts, keys that are distinct
  and in the tree's order, each record's length, each data file's size. Another major version
  and an unknown `[requires]` feature are refused by name. A reader of one variable of one
  block makes one read.
- **`f32`** (point 2): a variable may be stored as `f32`; it writes and reads back bitwise,
  so that `outputs-cast` needs no change to `ndf`.
- **`listing`:** the finished outputs of a run, `<run>/<name>/NNNNNN.ndf/`, in number order. It
  lists only names that end in `.ndf`, so never a `.partial` or `.old` directory
  (ADR-20261217-0001, point 7). It also lists the scalars files `<run>/<name>.jsonl`.
- **The committed fixture** (ADR-20261217-0003, Enforcement): a small output that `ndf` writes (two
  blocks in two data files, a face-centred variable, an `f32` variable beside the `f64` ones, an
  unknown key and an unknown section), committed under `crates/ndf/tests/fixtures/`, and the test
  `the_committed_fixture_is_what_ndf_writes`, which writes it again and compares it byte for byte.
  The fixture's `[build]` fields are fixed values that the test passes in, so it does not change
  with every commit. `ndf-crate`'s `CODEOWNERS` line covers it, so that regenerating the fixture to
  match new output needs the code owner (ADR-20261217-0003, Enforcement). Under Bazel an integration
  test reads only its package's `data`, so `crates/ndf/BUILD.bazel` lists the fixture's files as the
  tests' data.

The acceptance tests are those of ADR-20261217-0003's Enforcement and of points 3, 5, 6 and 7
of ADR-20261217-0001 that need no solver.

### outputs-checkpoint

The solver writes its outputs through `ndf`, and the old format goes. One PR, because every part
edits `cli.rs`, `output.rs` and `restart.rs`, and the determinism reader must follow in the same
PR.

- **Configuration** (ADR-20261217-0001, point 1). `[run]` gains `run.directory`, which replaces
  `output.directory`. `[output.<name>]` tables replace `output.time_interval` and
  `[diagnostics]`. Each names its `kind` and its interval, with no defaults: `checkpoint` (and
  later each reduction) takes `time_interval`, `scalars` takes `step_interval`. Refused, each
  with the allowed values: an unknown kind, the other kind's interval, and a name that is not
  lowercase letters, digits and `_` starting with a letter, and a name longer than its limit.
  The limit keeps every path under `PATH_BYTES_LIMIT`: `OUTPUT_NAME_BYTES_MAX` stays the 63
  bytes after the run directory, and the name's own limit is what is left of them after the
  fixed `/NNNNNN.ndf.partial/` and the longest file name `ndf` writes, a constant whose sum
  with those parts a compile-time assertion checks; `<name>.jsonl` fits in it too.
  `solver::config`'s schema gains a key pattern for a table whose name the user chooses.
- **The problem's definition** (ADR-20261217-0003, point 2). `Problem` gains a required constant
  `NAME`, and `Key` a field, with no default, that says whether the key defines the problem: the
  keys of the equation system, the boundaries and the problem's own settings do, the numerics'
  (such as the Courant number) do not. The index's `[problem]` records `NAME` and the system,
  and `[problem.parameters]` exactly the marked keys. Constants that shape the solution become
  keys (ADR-20261217-0001, point 5): the example's pulse bounds, `advection.pulse_start` and
  `advection.pulse_end`, so that a producer can rebuild the exact solution, and the boundaries,
  `mesh.boundary`, whose one allowed value is `"periodic"` while every run is periodic. Every
  configuration spells them out. So `[problem.parameters]` carries the boundaries as any
  other key, through the API `ndf` already has, and neither `ndf` nor its fixture changes.
- **Checkpoints.** Each output time is `<run>/<name>/NNNNNN.ndf/`, six digits, the output's own
  counter from 0. Init refuses a run whose end time and interval would write one output more
  than a million times, that is, a run whose counter would pass 999999, naming the interval to
  raise; it accepts a run whose last number is 999999 (point 2). The data are interior cells
  only; `configuration.toml` is `Config::to_toml`'s text.
- **Restart** reads a `.ndf` checkpoint: `restart <run>/<name>/NNNNNN.ndf`. It refuses another
  major version and compares builds as ADR-0041, point 7, says. It fills the ghost cells from
  the interior before the first stage, as the solver does at every stage. Of the scalars file
  it keeps what `diagnostics_kept` keeps of the diagnostics file today: the records of the
  steps before the checkpoint's, and that step's own when it falls on the interval; then it
  appends its own. A restart into the run's own directory writes over later outputs through
  `ndf`'s `.old` step and leaves the uninterrupted run's outputs and scalars file. The bitwise
  restart test, `an_interrupted_run_matches_an_uninterrupted_one_bitwise` (`m0-restart`'s),
  runs on the new container under its own name.
- **Scalars.** `solver::diagnostics` keeps its name and writes the `scalars` output, so that
  `m0-diagnostics`' acceptance tests keep theirs. The line format stays byte for byte
  (ADR-20261217-0003, point 8); the file is `<run>/<name>.jsonl`.
- **The old format goes:** `output-NNNNN.nami`, `format_version`, the header and the ghost
  cells in the file. `RESULTS_VERSION` does not change. The `gamma::skip` directives that go
  with the old code lower `crates/solver/src/cli.rs`'s gamma row in `xtask/expect-budget.txt`, as
  tidy's budget check asks.
- **No allocation.** `solver::output`'s
  `writing_a_checkpoint_over_an_existing_number_after_init_does_not_allocate` writes a
  checkpoint inside `assert_no_allocations`, over an existing number and over a left
  `.partial` directory, as `writing_an_output_after_init_does_not_allocate` does for today's
  format.
- **Tests that change.** Every acceptance test of a done task keeps its name and passes on the
  new container, among them: `m0-output`'s three (`write_then_read_round_trips_bits`,
  `header_records_every_version_field`, `blocks_land_at_their_offsets`, now through `ndf`),
  `m0-cli`'s `run_writes_outputs_and_diagnostics`, `m0-restart`'s three and
  `m0-diagnostics`' three, `determinism-hash`'s `same_seed_rerun_gives_the_same_hash` (it
  writes outputs), and the tests that use the old `[output]` keys, such as
  `crates/solver/tests/no_alloc_after_init.rs` (`alloc-after-init`),
  `crates/solver/tests/advection_reference.rs` (`m0-wire-references`) and `m0b-select`'s and
  `m0b-no-alloc`'s once done. Their bodies change with the format: no ghost cells, the index for
  the header, `[output.<name>]` for the configuration. The tests of the old format alone,
  such as its `format_version` refusal, go. That is a change of test assertions, so the PR
  asks the code owner for `changes-tests` (ADR-0033, point 7) and lists each test it rewrites
  or removes, and why.
- **`xtask/src/determinism.rs`** reads `.ndf` checkpoints from the bytes ADR-20261217-0003
  documents, with its own small reader as today, so that xtask links no nami crate and the
  hash does not trust the writer's own reader. It hashes the scalars file where it hashed the
  diagnostics file. The canonical configurations change to the new tables and keys. The hashes
  in `crates/solver/determinism.txt` stay as they are; CI's comparison proves it.

Protected: `xtask/src/determinism.rs` and `xtask/expect-budget.txt`. Not `changes-results`.

### outputs-cast

The outputs extension point's interface (ADR-0037, point 2: "the interface for user-defined
outputs comes with the first plan that needs one") and the kind `cast`.

- A technical ADR in `docs/decisions/` fixes the interface: an output kind declares its
  configuration keys, its variables (name, centring, component, type) and the size of each
  block's record, all at init; at an output time it fills caller-owned buffers from the state.
  `checkpoint` becomes the first implementation, `cast` the second. A problem crate adds its own
  kind statically, as other extension points compose (ADR-0037).
- **`cast`:** `variables` (the stored variables, by name, in the subset's string form, since it
  has no arrays: a comma-separated list), `precision` (`f32` or `f64`) and `time_interval`. The
  index records `kind = "cast"` and `precision`. A value beyond `f32`'s finite range fails the
  run with an error naming the variable, the cell and the fix, rather than writing an infinity.
  The cast itself rounds to nearest: a value of magnitude at most 2⁻¹⁵⁰, half of `f32`'s
  smallest subnormal, becomes zero, and larger subnormals stay subnormal (ADR-20261217-0001,
  point 1). The code adds no flush and no floor of its own.
- **The one conversion.** Rust's only `f64` to `f32` conversion is `as`, which the workspace
  denies twice, through `as_conversions` and `cast_possible_truncation` (`Cargo.toml`). The task
  writes it once, in one function, under one attribute that names both,
  `#[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = ...)]`, citing
  ADR-20261217-0001, point 1. tidy's budget counts one attribute as one suppression of the kind
  `clippy::as_conversions,clippy::cast_possible_truncation`
  (`xtask/src/tidy/workspace.rs`, `expect_kind`), so `xtask/expect-budget.txt` gains one row
  for that file with a count of 1, and its total rises by one; that waits for the code owner. A
  rounding routine of its own would be more code to get wrong than the one cast the IEEE
  standard defines.
- A test problem in `crates/solver/tests/outputs.rs` adds its own kind, to prove the interface
  is open.
