# Plan: the viewer, phase V1 (1D)

## Goal

Build phase V1 of the viewer that ADR-20261217-0004 decides, in `apps/`, as ADR-20261217-0002
allows:

- `apps/viewer-core`, with no GUI: runs and outputs read through `ndf`, requests answered by
  typed arrays, producers of exact solutions, plot scenes and their SVG;
- `apps/viewer`, the gpui app: it paints scenes, handles input, and renders any state to PNG
  headlessly for agents and tests;
- the crate `float`, into which `kernels::math` and `kernels::reduce` move, so that the viewer's
  square roots, logarithms and sums follow ADR-0005 without depending on `kernels`
  (ADR-20261217-0002, point 2).

V1's views (point 10): a profile with a time slider and overlaid runs drawn as steps; the
difference against an exact solution or another run, with L1, L2 and L∞ norms; convergence,
error against N with the fitted order; scalars over time; the space-time diagram u(x, t); and
SVG export of any of them.

The outputs plan (`docs/exec-plans/active/outputs/plan.md`) builds `ndf` and the solver's
outputs.

**Out of scope:** phases V2 to V5 (Later plans, below); derivations of fields (point 4, step 2),
since advection has none; several workers.

## Order

- **The apps-only tasks run beside M0b.** `viewer-scaffold` has no dependency. `plot-scene`,
  `heatmap`, `viewer-shell` and `scalars-view` need only it, so five tasks of this plan can be
  done before `rustdoc-gate`. None of them takes a square root, a logarithm or a sum over cells:
  axes use only arithmetic and `floor`, which ADR-0005 allows, and logarithmic axes come with
  `convergence-view`.
- **What reads outputs waits for `ndf-container`** (outputs plan), and so for `rustdoc-gate`:
  `run-model`, `producer-advection` and all that follows them. `reference-exact-public` is in
  `crates/` and waits for `rustdoc-gate` too.
- **`float-crate` waits for `tier-tag`** (guardrails), the last unfinished task before it that
  owns `xtask/src/tidy/registry.rs` and `xtask/fixtures/tidy`, where `direct-libm`'s allowed
  path and its fixtures live; that chain also holds strict-rust's `rustdoc-gate`,
  `markdown-title`, `retag-style-guide` and `review-tag-ratchet`. `floor-activation-count`,
  which also owns `registry.rs` but waits for M2, now waits for `float-crate`, so that this
  line does not wait for M2. `float-crate` also waits for `ndf-crate`, with which it shares
  `Cargo.lock`, `MODULE.bazel`, `xtask/tests/crate_graph.rs` and `viewer-core`'s manifest.
  `run-model` (sums over cells), `compare-view` (L2 norms) and `convergence-view` (logarithms)
  wait for it.
- **The views are one line in `apps/viewer/src`**, because each adds its view to the app's state
  and its actions (`app.rs`, `script.rs`). Their computations in `viewer-core` are separate
  files, so the core parts of `run-model`, `heatmap` and `producer-advection` run beside it.
- **`viewer-scaffold` comes before `lints-nightly-port`** (tracking-view), because both edit
  `xtask/src/dylint.rs`: the port then runs the lints on both apps.

```
viewer-scaffold ─┬─ plot-scene ─┬─ heatmap ─────────────────────────────────────┐
                 │              └─ viewer-shell ── scalars-view ─┐              │
                 ├─ ndf-crate (outputs) ── float-crate ──┐       │              │
ndf-container ───┴──────────────────────── run-model ─── profile-view           │
rustdoc-gate ── reference-exact-public ── producer-advection ── compare-view ── convergence-view
tier-tag ── float-crate                                         space-time-view ┘
```

**Protected tasks:** `viewer-scaffold` (manifests, `Cargo.lock`, `MODULE.bazel`, `bazel/`,
`xtask/`, `.github/`), `float-crate` (manifests, `clippy.toml`, `AGENTS.md`, `xtask/`; its rule
paths are a ratchet `edit`) and `reference-exact-public` (`crates/reference/`). The rest are in
`apps/` and merge on review, except a task that adds or changes a stored expectation under
`apps/viewer/tests/golden/` or `apps/viewer-core/tests/golden/`, which the scaffold makes
code-owned (ADR-20261217-0002, point 6): `profile-view` adds the first golden PNG and waits for
the code owner. **No task is `changes-results`:** `float-crate` moves code unchanged, and no
other task changes the solver.

## Rules for every task

- **Dependencies:** an app depends on gpui, `image`, `anyhow`, `task-model`, `ndf`,
  `reference` and `float`, and `viewer` on `viewer-core`; on nothing else (ADR-20261217-0002,
  points 1 and 3). `viewer-core` never depends on gpui, so it builds on a cluster with the
  pinned toolchain alone.
- **Math and sums** go through `float::math` and `float::reduce` (ADR-0005). Sums over cells run
  in the tree's order, so an answer is bitwise the same however the blocks are split
  (ADR-20261217-0004, point 2).
- **Plain values.** The core's API is requests and answers (point 2): a request names a run, an
  output, a time, a variable and a view with the samples it needs; the answer is a typed array
  with its coordinates and the precision it came from. Each answer is a map over the blocks it
  touches, then a combine. Every answer writes as JSON with a hash of its data (point 7).
- **Tests assert numbers and the structure of scenes in their code** (point 7). Stored
  snapshots of scenes, SVG text and images are few, compare bit for bit, and live in
  `apps/viewer-core/tests/golden/`; golden PNGs are few, per platform, with a tolerance, in
  `apps/viewer/tests/golden/`. Both are code-owned, so a task that needs one says so. The
  render tests run on Linux in `gate (tests)` with Mesa's lavapipe, and on macOS in the
  workflow that is not a required check.
- **Every new view and request names its test** in its task section (Enforcement).
- TigerStyle applies in full: assertions, functions of at most 70 lines, `u32` newtypes from
  `base` where the core indexes cells. Floats are `f64` in the core; a value read as `f32` is
  labelled as such in the answer.

## Tasks

### viewer-scaffold

Create both packages, in the shape of `apps/taskui` (ADR-20261201-2115):

- `apps/viewer-core/Cargo.toml` (`anyhow`, `image`, `reference` and `task-model`, for its JSON
  parser) and `apps/viewer/Cargo.toml` (gpui at taskui's pinned revision, with taskui's
  features and Linux-only `gpui_wgpu`, `image`, `anyhow`, `viewer-core`); a `BUILD.bazel` each,
  one `cargo_package` call; `Cargo.lock`; `MODULE.bazel`'s `WORKSPACE_MANIFESTS` and its lock.
  `ndf` and `float` are added by `ndf-crate` and `float-crate` once they exist.
- **Module lists,** so that later tasks never touch `lib.rs` or `main.rs`'s list. `viewer-core`:
  `scene`, `axes`, `svg`, `colormap`, `raster`, `scalars`, `run`, `request`, `field`,
  `producer`, `compare`, `convergence`, `spacetime`. `viewer`: `app`, `headless`, `paint`,
  `script`, `snapshot`, `export`, `views` (with `profile`, `scalars`, `compare`, `convergence`,
  `spacetime`). Each module starts with its doc, which says what it will hold and which ADR
  point it implements.
- **Headless render.** `viewer::headless` renders the empty window to PNG, as taskui does;
  `an_empty_window_renders_at_the_window_size` checks the size and that the image is not one
  colour.
- **Bazel:** `bazel/cargo_package.bzl` gives `viewer`'s tests the lavapipe and fonts
  environment that it gives taskui's (today it tests `name != "taskui"`).
- **dylint** skips `viewer` by name (ADR-20261217-0002, point 5): `SKIPPED` in
  `xtask/src/dylint.rs` gains it, and `the_lints_skip_only_taskui`, which pins the list and
  takes `viewer` as its linted app, is rewritten as `the_lints_skip_only_taskui_and_viewer`,
  whose planted workspace takes another app as the linted one. The rewrite needs the
  `changes-tests` label (ADR-0033, point 7); the PR asks for it and says why.
- **macOS:** `.github/workflows/taskui.yml` gains a `viewer (macos)` job beside `taskui (macos)`,
  and its paths gain `crates/ndf/**`, `crates/float/**`, `crates/reference/**` and
  `crates/base/**`, which the viewer builds from. Renaming the file for all gpui apps would edit
  `xtask/tests/workflows.rs`, which `rustdoc-gate` and `determinism-matrix` own, so it waits for
  an issue after them.
- **`.github/CODEOWNERS`** gains `/apps/viewer/tests/golden/ @cxkoda` and
  `/apps/viewer-core/tests/golden/ @cxkoda` (ADR-20261217-0002, point 6).
- **`xtask/tests/crate_graph.rs`** gains `no_app_depends_on_solver_or_kernels`, in the shape of
  `taskui_does_not_depend_on_xtask`: no app under `apps/` reaches `solver` or `kernels`,
  directly or through another crate.

Protected: everything but `apps/viewer*/src` and the BUILD files. List them in the PR.

### float-crate

Create `crates/float` and move `crates/kernels/src/math.rs` and `crates/kernels/src/reduce.rs`
into it, with their tests, unchanged (ADR-20261217-0002, point 2).

- `float` is `no_std` without `alloc` and depends on `libm` alone. `kernels` depends on it and
  re-exports both modules (`pub use float::{math, reduce};`), so every path `kernels::math` and
  `kernels::reduce` stays valid. `kernels::tests::math_and_reduce_are_floats_modules` checks
  that the re-exported functions are `float`'s.
- `apps/viewer-core` gains `float` as a dependency (manifest and BUILD file).
- **Tidy:** `direct-libm`'s allowed path (`xtask/src/tidy/registry.rs`) and the one place that
  may handle a platform difference (`xtask/src/tidy/tokens.rs`) move to
  `crates/float/src/math.rs`; `extern-crate-std` (`xtask/src/tidy/rust_source.rs`) keeps
  `crates/float` free of `std`; tidy's scope of a path (`xtask/src/tidy.rs`) treats `float` as
  it treats `kernels`. Their fixtures and tests follow. Rewriting tests that pin those paths
  needs the `changes-tests` label. The rule files are rule paths, so this is a ratchet `edit`.
- **clippy.toml's reasons** name `float::math` instead of `kernels::math`.
- **`xtask/tests/crate_graph.rs`:** `float_depends_only_on_libm`, and
  `kernels_depends_only_on_base_and_libm` becomes `kernels_depends_only_on_base_float_and_libm`
  (`changes-tests`).
- **AGENTS.md**'s repository map gains `crates/float`, and `crates/kernels`'s row points to it
  for `math` and `reduce`.
- `docs/TIGER_STYLE.md` and the dylint lint `nami_float_reduction` name `kernels::math` and
  `kernels::reduce`, which stay valid through the re-export. Their owners
  (`retag-style-guide`, `lints-nightly-port`) are not this task's, so a follow-up issue points
  them at `float`.

Protected: the manifests, `Cargo.lock`, `MODULE.bazel`, `clippy.toml`, `AGENTS.md` and
`xtask/`. List them in the PR.

### plot-scene

A plot is a scene (point 5): polylines, markers, rectangles, raster images and text with an
anchor and a font, in a frame with data and pixel coordinates.

- `axes`: linear axes, ticks at round numbers (1, 2, 5 × 10ᵏ), found with a bounded loop over
  decades and `floor`, tick labels, a legend. A range of one value is widened by a stated rule.
- `scene`: a line plot and a step plot. A step plot draws each cell as a flat segment over its
  extent, since values are cell averages.
- `svg`: the SVG writer in plain Rust. Text is escaped, coordinates are written in a fixed
  format so that the text is deterministic. Rasters come with `heatmap`. The expected SVG text
  is written in the test's code, so the task needs no stored snapshot.

Fonts: a scene names a font and a size; the SVG writer emits them, and the gpui painter measures
them (`viewer-shell`). The scene's layout takes text widths from a measurer that the back end
supplies, so the SVG and the window lay out alike.

### heatmap

- `colormap`: constant tables (a perceptual sequential map and a diverging one), 256 entries
  each, looked up by index.
- `raster`: a 2D array of `f64` and a range give a raster of RGBA pixels, one per value. A value
  outside the range is an error, not a clamp. NaN is a bug.
- `svg` embeds a raster as a PNG (`image`) at the data's resolution, not the window's.

### viewer-shell

The app around scenes, the agent driver and SVG export.

- `paint`: paints a scene with gpui (paths, quads, text, images from raw pixels), measuring text
  with gpui's text system.
- `script` and `snapshot`: the agent interface of ADR-20261201-2115, point 5, as taskui has it:
  a script of actions, the state as JSON, a text snapshot, and a headless PNG of any state.
- `export`: an action that writes the current scene as SVG through `viewer_core::svg`.
- `app`: the state and the view switcher, with no view yet but a test scene.

### scalars-view

Scalars over time (point 10): the drift of each total relative to its first value, the time step
and the activation counts, against the step or the time.

- `viewer_core::scalars` reads a JSON Lines file with `task-model`'s JSON parser. It takes any
  path, so it reads `diagnostics.jsonl` today and `<run>/<name>.jsonl` once `outputs-checkpoint`
  merges, with no change. It ignores unknown keys (ADR-20261217-0003, point 8), and a malformed
  line is an error that names its number.
- `viewer::views::scalars` plots one series per total.

### run-model

Runs, outputs and the first request, the profile.

- `run`: a run is a directory. It lists its outputs and their times through `ndf::listing`, and
  `poll` lists it again, once a second when live (point 6), seeing only finished outputs: never
  a `.partial` or `.old` directory.
- `request`: a profile along x of one variable at one time, at the samples the view asks for. It
  maps over the blocks that the profile touches and concatenates their interior values. With
  fewer samples than cells it returns the samples asked for, each the average of whole cells,
  summed with `float::reduce` in the tree's order, so that bytes grow with pixels, not cells,
  and the answer is the same however the blocks are split (point 2). Answers write as JSON with
  a hash of their data.
- `field`: the lookup order of point 4: a stored variable first; derivations (none for
  advection); otherwise unavailable, naming the missing inputs.

Tests write outputs with `ndf`'s writer, with one block and with several, so they need no solver.

### profile-view

The profile view: a time slider over the output times, several runs overlaid, each drawn as
steps, one legend entry per run. It adds the first golden PNG, per platform, with a tolerance,
under `apps/viewer/tests/golden/`, so it waits for the code owner.

### reference-exact-public

Make `reference::advection::exact_cell_averages` and its types `Profile` and `Shape` public
(point 3), with docs that state the function's limits: a cell count that is a power of two from
4 to 2²⁰, and a shift of magnitude at most 1. Nothing else in `reference` changes, and no
threshold. The test `crates/reference/tests/public_api.rs` calls it from outside the crate, so
it fails to compile while the function is private.

Protected: `crates/reference/`.

### producer-advection

Producers (point 3) and the first one.

- `accepts(definition)` reads the index's `[problem]`, `[problem.parameters]` and `[mesh]` and
  refuses, naming the key, any parameter it does not cover, any value it cannot reproduce, and
  a cell count outside the function's limits, naming the limit (a power of two from 4 to 2²⁰).
  A problem's name alone selects nothing.
- `times()`: any time, or a list. `averages(variable, cells, time)` returns cell averages and
  says whether they are exact or come from quadrature with a bound.
- The advection producer covers `advection.speed`, `advection.profile`, `advection.pulse_start`
  and `advection.pulse_end`, and periodic boundaries; it answers at any time, on the run's own
  cells. It reduces the shift a·t modulo the period before it calls
  `reference::advection::exact_cell_averages`, which takes a shift of magnitude at most 1, and
  its averages equal `reference`'s bit for bit, tested at a time whose shift passes one period.

### compare-view

The difference of two answers at one time: a run against a producer, or a run against another
run on the same cells. A time that only one side has is refused (the viewer never interpolates in
time). The norms L1, L2 and L∞ are computed with `float::reduce` and `float::math::sqrt` over the
concatenated answer in the tree's order, so that they are the same however the blocks are
split. The view shows the difference and its norms.

### convergence-view

Error against N over runs of one problem at several resolutions, each against its producer at a
time all have, with the order fitted by least squares on log error against log N, through
`float::math` and `float::reduce`. Fewer than two resolutions, or runs of different problems,
are refused. It adds logarithmic axes to `axes`, ticked at powers of ten.

### space-time-view

The space-time diagram of a 1D run: one row per output time, in order, each the run's profile
at the view's samples, drawn as a raster with a colourbar. A run that is not 1D is refused.

## Later plans

Each phase is its own plan, written when V1 is done (ADR-20261217-0004, point 10):

- **V2, 2D:** slice heatmaps with a colourbar and a shared range; difference maps; line-outs;
  block outlines; linked panels; in-plane vectors (arrows, streamlines, line integral
  convolution); histograms and phase plots. Derivations of fields start with the first system
  that has them (Euler, M2), with the tests of point 4: the lookup order; the pressure from
  `f32` Euler variables at M = 2 within its bound of the `f64` one; an MHD derivation's bound
  (with V4); and each refusal, a bound past 1 % in any cell, div B from `f32` faces, and a zero
  denominator, each naming the cell and the fix (open a checkpoint).
- **V3, the server:** `viewer-server` answers the same requests over stdin and stdout, started
  through `ssh`; the viewer then always talks to a server, local or remote (point 8). Its first
  task adds the test that the server serves a request over pipes (ADR-20261217-0002, point 7).
- **V4, 3D MHD, after M7:** three orthogonal slices, projections, div B, field lines,
  isosurfaces, CPU volume rendering. **Many workers wait for a policy ADR** on how workers talk
  (ADR-20261217-0004, point 8; ADR-20261217-0002, point 7): ADR-0039's transport is a nami crate
  that no app may depend on, and its rendezvous listens on a port. V4's plan gives its
  many-worker task a dependency on the task that brings that ADR, and its test that an answer
  other than a volume render is bitwise the same with one or several workers. Until then one
  server reads the whole run.
- **V5, a CLI:** plot specifications in; SVG or PNG, JSON numbers and data hashes out.
