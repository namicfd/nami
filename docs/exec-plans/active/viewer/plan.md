# Plan: the viewer, phase V1 (1D)

## Goal

Build phase V1 of the viewer that ADR-20261217-0004 decides, in `apps/`, as ADR-20261217-0002
allows:

- `apps/viewer-core`, with no GUI: runs and outputs read through `ndf`, requests answered by
  typed arrays, producers of exact solutions, plot scenes and their SVG;
- `apps/viewer`, the gpui app: it paints scenes, handles input, and renders any state to PNG
  headlessly for agents and tests.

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
  `heatmap`, `viewer-shell` and `scalars-view` need only it, so four tasks of this plan can be
  done before `rustdoc-gate`.
- **What reads outputs waits for `ndf-container`** (outputs plan), and so for `rustdoc-gate`:
  `run-model`, `producer-advection` and all that follows them. `reference-exact-public` is in
  `crates/` and waits for `rustdoc-gate` too.
- **The views are one line in `apps/viewer/src`**, because each adds its view to the app's state
  and its actions (`app.rs`, `script.rs`). Their computations in `viewer-core` are separate
  files, so the core parts of `run-model`, `heatmap` and `producer-advection` run beside it.
- **`viewer-scaffold` comes before `lints-nightly-port`** (tracking-view), because both edit
  `xtask/src/dylint.rs`: the port then runs the lints on both apps.

```
viewer-scaffold ─┬─ plot-scene ─┬─ heatmap ───────────────────────────────┐
                 │              └─ viewer-shell ── scalars-view ─┐        │
ndf-container ───┼─ run-model ───────────────────── profile-view ┘        │
rustdoc-gate ── reference-exact-public ─┐                │                │
                 └──────────── producer-advection ── compare-view ── convergence-view ── space-time-view
```

**Protected tasks:** `viewer-scaffold` (manifests, `Cargo.lock`, `MODULE.bazel`, `bazel/`,
`xtask/`, `.github/`) and `reference-exact-public` (`crates/reference/`). The rest are in
`apps/` outside the goldens and merge on review. `profile-view` adds the first golden PNG under
`apps/viewer/tests/golden/`, which the scaffold makes code-owned, so that task waits for the code
owner too. **No task is `changes-results`:** none changes the solver.

## Rules for every task

- **Dependencies:** an app depends on gpui, `image`, `anyhow`, `task-model`, `ndf` and
  `reference`, and `viewer` on `viewer-core`; on nothing else (ADR-20261217-0002, points 1
  and 2). `viewer-core` never depends on gpui, so it builds on a cluster with the pinned
  toolchain alone.
- **Plain values.** The core's API is requests and answers (ADR-20261217-0004, point 2): a
  request names a run, an output, a time, a variable and a view with the samples it needs; the
  answer is a typed array with its coordinates and the precision it came from. Each answer is
  a map over the blocks it touches, then a combine, so that it is bitwise the same however the
  blocks are split. Every answer writes as JSON with a hash of its data (point 7).
- **Tests compare numbers, scenes and SVG text bit for bit** (point 7). Golden PNGs are few, per
  platform, with a tolerance; the render tests run on Linux in `gate (tests)` with Mesa's
  lavapipe, and on macOS in the workflow that is not a required check.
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
  `ndf` is added by `ndf-crate` once it exists.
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
- **dylint** skips `viewer` by name (ADR-20261217-0002, point 4): `SKIPPED` in
  `xtask/src/dylint.rs` gains it, and `the_lints_skip_only_taskui` becomes
  `the_lints_skip_only_taskui_and_viewer`, whose planted workspace gains another app that is
  linted. strict-rust's `test-integrity` reports the renamed test, so the PR asks for the
  `changes-tests` label and says why.
- **macOS:** `.github/workflows/taskui.yml` gains a `viewer (macos)` job beside `taskui (macos)`,
  and its paths gain `crates/ndf/**`, `crates/reference/**` and `crates/base/**`, which the
  viewer builds from. Renaming the file for all gpui apps would edit
  `xtask/tests/workflows.rs`, which `rustdoc-gate` and `determinism-matrix` own, so it waits for
  an issue after them.
- **`.github/CODEOWNERS`** gains `/apps/viewer/tests/golden/`, as for taskui.
- **`xtask/tests/crate_graph.rs`** gains `the_viewer_reaches_no_solver_or_kernels`: both apps
  reach no `solver`, `kernels`, `mesh` or `xtask`, and `viewer-core` reaches no gpui.

Protected: everything but `apps/viewer*/src` and the BUILD files. List them in the PR.

### plot-scene

A plot is a scene (point 5): polylines, markers, rectangles, raster images and text with an
anchor and a font, in a frame with data and pixel coordinates.

- `axes`: linear and logarithmic axes, ticks at round numbers (1, 2, 5 × 10ᵏ) or powers of ten,
  tick labels, a legend.
- `scene`: a line plot and a step plot. A step plot draws each cell as a flat segment over its
  extent, since values are cell averages.
- `svg`: the SVG writer in plain Rust. Text is escaped, coordinates are written in a fixed
  format so that the text is deterministic. Rasters come with `heatmap`.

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
  `poll` lists it again, once a second when live (point 6), seeing only finished outputs.
- `request`: a profile along x of one variable at one time, at the samples the view asks for. It
  maps over the blocks that the profile touches and concatenates their interior values. With
  fewer samples than cells it returns the samples asked for, each the average of whole cells, so
  that bytes grow with pixels, not cells (point 2). Answers write as JSON with a hash of their
  data.
- `field`: the lookup order of point 4: a stored variable first; derivations (none for
  advection); otherwise unavailable, naming the missing inputs.

Tests write outputs with `ndf`'s writer, with one block and with several, so they need no solver.

### profile-view

The profile view: a time slider over the output times, several runs overlaid, each drawn as
steps, one legend entry per run. It adds the first golden PNG, per platform, with a tolerance.
Protected for that file (`apps/viewer/tests/golden/`).

### reference-exact-public

Make `reference::advection::exact_cell_averages`, `Profile` and `Shape` public (point 3), with
docs. `exact_cell_averages`'s asserts hold for its own callers; the public API adds a checked
constructor, so that a viewer's invalid pulse or a cell count that is not a power of two is an
error that a producer reports, not a panic. Nothing else in `reference` changes, and no
threshold.

Protected: `crates/reference/`.

### producer-advection

Producers (point 3) and the first one.

- `accepts(definition)` reads the index's `[problem]` and `[problem.parameters]` and refuses,
  naming the key, any parameter it does not cover, and any value it cannot reproduce. A
  problem's name alone selects nothing.
- `times()`: any time, or a list. `averages(variable, cells, time)` returns cell averages and
  says whether they are exact or come from quadrature with a bound.
- The advection producer covers `advection.speed`, `advection.profile`, `advection.pulse_start`
  and `advection.pulse_end`, and periodic boundaries; it answers at any time, on the run's own
  cells, through `reference::advection::exact_cell_averages`, and its averages equal
  `reference`'s bit for bit.

### compare-view

The difference of two answers at one time: a run against a producer, or a run against another
run on the same cells. A time that only one side has is refused (the viewer never interpolates in
time). The norms L1, L2 and L∞ are computed over the concatenated answer in global cell order,
so that they are the same however the blocks are split. The view shows the difference and its
norms.

### convergence-view

Error against N over runs of one problem at several resolutions, each against its producer at a
time all have, on log axes, with the order fitted by least squares on log error against log N.
Fewer than two resolutions, or runs of different problems, are refused.

### space-time-view

The space-time diagram of a 1D run: one row per output time, in order, each the run's profile
at the view's samples, drawn as a raster with a colourbar. A run that is not 1D is refused.

## Later plans

Each phase is its own plan, written when V1 is done (ADR-20261217-0004, point 10):

- **V2, 2D:** slice heatmaps with a colourbar and a shared range; difference maps; line-outs;
  block outlines; linked panels; in-plane vectors (arrows, streamlines, line integral
  convolution); histograms and phase plots. Derivations of fields start here, with the tests of
  point 4.
- **V3, the server:** `viewer-server` answers the same requests over stdin and stdout, started
  through `ssh`; the viewer then always talks to a server, local or remote (point 8). Its first
  task adds the test that the server serves a request over pipes (ADR-20261217-0002, point 5).
- **V4, 3D MHD, after M7:** three orthogonal slices, projections, div B (refused from `f32`
  faces), field lines, isosurfaces, CPU volume rendering, many workers over Morton ranges, and
  the test that an answer is the same with one or several workers.
- **V5, a CLI:** plot specifications in; SVG or PNG, JSON numbers and data hashes out.
