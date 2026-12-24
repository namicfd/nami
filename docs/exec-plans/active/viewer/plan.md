# Plan: the viewer, phase V1 (1D)

## Goal

Build phase V1 of the viewer that ADR-20261217-0004 decides, in `apps/`, as ADR-20261217-0002
allows:

- `apps/viewer-core`, with no GUI: runs and outputs read through `ndf`, requests answered by
  typed arrays, producers of exact solutions, plot scenes and their SVG;
- `apps/viewer`, the gpui app: it paints scenes, handles input, opens a window on a Wayland
  desktop, and renders any state to PNG headlessly for agents and tests.

V1's views (point 10): a profile with a time slider and overlaid runs drawn as steps; the
difference against an exact solution or another run, with L1, L2 and L∞ norms; convergence,
error against N with the fitted order; scalars over time; the space-time diagram u(x, t); and
SVG export of any of them.

The outputs plan (`docs/exec-plans/active/outputs/plan.md`) builds `ndf` and the solver's
outputs.

**Out of scope:** phases V2 to V5 (Later plans, below); derivations of fields (point 4, step 2),
since advection has none; several workers.

## Order

- **The viewer runs next to M1, and M1 never waits for the viewer** (Dave's 12-17 rulings), so
  that the window's profile view is ready for M1's runs. It reads `.ndf` outputs only, which
  the solver writes from the outputs plan's `outputs-checkpoint` on, and that task comes before
  M1's `m1-example`, so M1's runs show in the view during M1. The chain to that view waits
  neither for `rustdoc-gate` nor for an M1 task: the outputs plan's `ndf-crate`,
  `test-binaries` and `ndf-container`, and `viewer-scaffold`, `plot-scene`, `viewer-headless`,
  `viewer-shell`, `viewer-window`, `run-model` and `profile-view`. No task of M1 or of the
  outputs plan waits for a task of this plan. The rest of this plan waits for `rustdoc-gate`,
  and so for all of M1 and the outputs plan: `heatmap`, `scalars-view`,
  `reference-exact-public`, `producer-advection`, `compare-view`, `convergence-view` and
  `space-time-view`.
- **Each policy ADR is its task's only file in `docs/design`.** `viewer-scaffold`,
  `viewer-headless` and `m1-reference-exact` (plan `m1-burgers`, under its fallback only) each
  add one policy ADR, and each owns only that file, not all of `docs/design`, so
  `viewer-scaffold` no longer waits for `m1-reference-exact`. An ADR's ID is the UTC minute
  that `cargo xtask adr new` starts it in, and agents never type one (ADR-20261128-1856,
  point 2), so the owner path names the slug and holds `YYYYMMDD-HHMM` in the ID's place:
  `docs/design/YYYYMMDD-HHMM-golden-comparison-beside-its-images.md` for the scaffold,
  `docs/design/YYYYMMDD-HHMM-viewer-text-system-indirection.md` for `viewer-headless`. The
  task's PR writes its ADR's real file name into its own `owner_paths`.
  `cargo xtask task check-pr` reads the owner paths at the base, so on that PR it warns,
  without failing, about the ADR file and about the edit to `tasks.json`. Both warnings are
  expected.
- **`rustdoc-gate` (strict-rust) comes after the chain, and after M1 and the outputs plan.** It
  owns all of `crates/`, `xtask/src/tidy/workspace.rs` and `xtask/src/tidy/rust_source.rs`, so
  it waits for `ndf-crate`, `test-binaries`, `ndf-container` and `viewer-headless` instead of
  they for it.
  Its doc and `cross-ref` checks then land on apps that exist, so it also owns
  `apps/viewer/src`, `apps/viewer/tests`, `apps/viewer-core/src` and `apps/viewer-core/tests`,
  to fix its firings there as it does taskui's, and waits for `profile-view`, the chain's last
  task in them. `heatmap` and `scalars-view`, which own files there too, wait for it. It also
  waits for M1's `m1-example` (plan `m1-burgers`, decision 6) and the outputs plan's
  `outputs-cast`, and strict-rust's `determinism-matrix`, which `m1-example` waits for, no
  longer waits for it. So no M1 task waits for this chain.
- **The viewer follows the outputs plan's first task.** `viewer-scaffold` waits for `ndf-crate`
  (outputs plan), because both edit `Cargo.lock`, `MODULE.bazel` and its lock, the root
  `BUILD.bazel`, `xtask/tests/crate_graph.rs`, `.github/CODEOWNERS` and
  `xtask/src/pull_request.rs`. The scaffold waits, not `ndf-crate`, so that no task of M1 or
  of the outputs plan waits on this plan's policy approvals (the ADRs of `viewer-scaffold`
  and `viewer-headless`), and so that the scaffold can add `ndf` to `viewer-core`.
  `viewer-shell` waits for `viewer-headless`.
- **What reads outputs waits for `ndf-container`** (outputs plan): `run-model`,
  `producer-advection` and all that follows them. `reference-exact-public` is in `crates/` and
  waits for `rustdoc-gate`, and for M1's `m1-reference-contract`, which owns
  `crates/reference/src/advection.rs`; `producer-advection` waits for it. `convergence-view`,
  which adds a logarithm to `kernels::math`, comes after them.
- **The views are one line in `apps/viewer/src`**, because each adds its view to the app's state
  and its actions (`app.rs`, `script.rs`): `viewer-shell`, `viewer-window`, `profile-view`,
  `scalars-view`, `compare-view`, `convergence-view`, `space-time-view`. `viewer-window` is no
  view, but it edits `main.rs` and `window.rs`, as `profile-view` does, so one must wait for the
  other; it comes right after `viewer-shell`, so that `profile-view` can be used in a window
  (the code owner's ruling on #1052). That edge costs time: `rustdoc-gate` waits for
  `profile-view`, so it, all of M2 and every other task behind it now also wait for
  `viewer-window`, its approval and its precondition. `profile-view` no longer waits for
  `scalars-view`, which follows it. Their computations in `viewer-core` are separate files, so
  the core parts of `run-model` and `producer-advection` run beside it.
- **`heatmap` has a place in that line, between `scalars-view` and `compare-view`** (#1097). It is
  no view, but its new scene item needs an arm in `paint.rs` and one in `snapshot.rs`, so it
  cannot run beside a task that owns all of `apps/viewer/src`. `compare-view` waits for
  `reference-exact-public` and then `producer-advection` anyway, which can run beside
  `scalars-view` and `heatmap`. `heatmap` is the second of its pair because only
  `space-time-view` uses its raster.
- **`viewer-scaffold` comes before `lints-nightly-port`** (tracking-view), because both edit
  `xtask/src/dylint.rs`. The port also owns `apps/viewer/src` and `apps/viewer/tests`, to fix
  the lints' firings there, so it waits for `space-time-view`, the last task of this plan that
  owns them.

```
ndf-crate → viewer-scaffold → plot-scene
viewer-scaffold → viewer-headless
viewer-headless, plot-scene → viewer-shell → viewer-window → profile-view
test-binaries → profile-view
viewer-scaffold, ndf-container → run-model → profile-view
ndf-crate, test-binaries, ndf-container, viewer-headless, profile-view → rustdoc-gate
m1-example (M1), outputs-cast (outputs plan) → rustdoc-gate
profile-view, rustdoc-gate → scalars-view
plot-scene, rustdoc-gate, scalars-view → heatmap
m1-reference-contract, rustdoc-gate → reference-exact-public → producer-advection
viewer-scaffold, ndf-container → producer-advection
profile-view, scalars-view, heatmap, producer-advection → compare-view → convergence-view
convergence-view, heatmap → space-time-view
```

**Protected tasks:** `viewer-scaffold` (manifests, `Cargo.lock`, `MODULE.bazel`, `deny.toml`,
`.github/`, a policy ADR), `viewer-headless` (a policy ADR, `.github/`), `viewer-window` (a
manifest, `Cargo.lock`, `MODULE.bazel` and its lock, `.cargo/`, `.github/`) and
`reference-exact-public` (`crates/reference/`). The rest merge on
review, except a task that adds or changes a stored expectation under
`apps/viewer/tests/golden/` or `apps/viewer-core/tests/golden/`, which the scaffold makes
code-owned (ADR-20261217-0002, point 5): `profile-view` adds the first golden PNG and waits for
the code owner. **No task is `changes-results`:** none changes the solver, and
`convergence-view`'s new `kernels::math` wrapper is used by no kernel.

## Rules for every task

- **Dependencies:** an app depends on gpui, `image`, `anyhow`, `task-model`, `base`,
  `kernels`, `ndf` and `reference`, and `viewer` on `viewer-core`; on nothing else, and never on
  `solver` (ADR-20261217-0002, points 1 and 2). `viewer-core` never depends on gpui, so it
  builds on a cluster with the pinned toolchain alone.
- **Math and sums** go through `kernels::math` and `kernels::reduce` (ADR-0005). A task that
  needs a function `kernels::math` lacks adds the wrapper there, in its owner paths. A sum takes
  each block's partial with `kernels::reduce::sum_compensated`, then sums the partials in the
  tree's order with `sum_compensated` again: the grouping follows the mesh's blocks, so an
  answer is bitwise the same however those blocks are split among workers (ADR-20261217-0004,
  point 2). It is not the same for another mesh: a compensated sum regrouped can round
  differently (`[1e16, 1, -1e16, 1]` sums to 2 as one block and to 0 as two). V1 has one
  worker, so the test across workers waits for the phase that adds them (point 2's
  Enforcement); V1's tests check the grouping itself.
- **Plain values.** The core's API is requests and answers (point 2): a request names a run, an
  output, a time, a variable and a view with the samples it needs; the answer is a typed array
  with its coordinates and the precision it came from. Each answer is a map over the blocks it
  touches, then a combine. Every answer writes as JSON with a hash of its data (point 7).
- **Tests assert numbers and the structure of scenes in their code** (point 7). Stored
  snapshots of scenes, SVG text and images are few, compare bit for bit, and live in
  `apps/viewer-core/tests/golden/`; golden PNGs are few, per platform, with a tolerance, in
  `apps/viewer/tests/golden/`. Both are code-owned, so a task that needs one says so. The
  render tests run on Linux in `gate (tests)` with Mesa's lavapipe. On macOS they are compiled
  out, as taskui's are: gpui's Metal renderer works only on the main thread. There the
  workflow that is not a required check runs the other tests and a render through the app's
  binary (ADR-20261217-0004, Enforcement, point 7).
- **Every new view and request names its test** in its task section (Enforcement).
- TigerStyle applies in full: assertions, functions of at most 60 lines of code, `u32` newtypes
  from `base` where the core indexes cells. Floats are `f64` in the core; a value read as `f32` is
  labelled as such in the answer.

## Tasks

### viewer-scaffold

Create both packages, in the shape of `apps/taskui` (ADR-20261201-2115):

- `apps/viewer-core/Cargo.toml` (`anyhow`, `image`, `base`, `kernels`, `reference`, `ndf` and
  `task-model`, for its JSON parser, also in its `BUILD.bazel`'s `workspace_deps`) and
  `apps/viewer/Cargo.toml` (gpui at taskui's pinned revision, with taskui's features;
  `gpui_platform` at the same revision, with taskui's features, for `viewer-headless`'s headless
  platform and renderer; Linux-only `gpui_wgpu`; `image`, `anyhow`, `viewer-core`, and `task-model`
  for the JSON of `viewer-shell`'s agent interface, also in its `BUILD.bazel`'s `workspace_deps`, as
  taskui has it); a `BUILD.bazel` each, one `cargo_package` call; `Cargo.lock`; `MODULE.bazel`'s
  `WORKSPACE_MANIFESTS` and its lock.
- **Module lists,** so that later tasks never touch `lib.rs` or `main.rs`'s list. `viewer-core`:
  `scene`, `axes`, `svg`, `colormap`, `raster`, `scalars`, `run`, `request`, `field`,
  `producer`, `compare`, `convergence`, `spacetime`. `viewer`: `app`, `headless`, `paint`,
  `script`, `snapshot`, `export`, `views` (with `profile`, `scalars`, `compare`, `convergence`,
  `spacetime`). Each module starts with its doc, which says what it will hold and which ADR
  point it implements.
- **No headless render yet.** Rendering needs gpui's text system as an
  `Arc<dyn PlatformTextSystem>`, which tidy's `kernel-indirection` allows only through
  taskui's row of `INDIRECTION_EXCEPTIONS`. That is `viewer-headless`'s, below. The scaffold's
  `headless` module holds only its doc.
- **Bazel:** `bazel/cargo_package.bzl` gives `viewer`'s tests the lavapipe and fonts
  environment that it gives taskui's (today it tests `name != "taskui"`).
  `xtask::bazel_hermetic::taskui_tests_get_only_the_pinned_driver_and_fonts` pins that gate to
  taskui alone, so it is rewritten as `the_gui_apps_tests_get_only_the_pinned_driver_and_fonts`,
  for both apps and no other package; the PR asks for `changes-tests` for it too.
- **Two done tasks' acceptance names change.** Both rewritten tests are acceptance tests of
  done tasks: `the_lints_skip_only_taskui` of `taskui-scaffold` (tracking-view) and
  `taskui_tests_get_only_the_pinned_driver_and_fonts` of `hermetic-taskui-lavapipe`
  (hermetic-bazel). A name that kept saying "only taskui" would no longer be true, so the PR
  renames them and points those two tasks' `acceptance` at the new names in the same commit,
  leaving their `passes` as they are. Each new test checks all the old one did, for taskui,
  and adds the viewer. The PR names both edits and why. The done sections of
  `hermetic-bazel/plan.md` and `tracking-view/plan.md` keep the old names as history.
- **Golden tests use a layout Bazel already models.** `cargo_package` refuses
  `tests/<dir>/main.rs` (`UNMODELLED`; ADR-20261204-1031, Enforcement, point 1, kept by
  ADR-20261206-1902), so the macro is not changed for it. Each app's comparison is the plain
  integration test `tests/golden.rs`, one file with its tolerance constants, and its images
  sit in `tests/golden/`. The package's `BUILD.bazel` lists each image in `cargo_package`'s
  `data`, the form tidy's `build-file-form` allows, so the task that adds an image adds its
  line there. ADR-20261217-0002, point 5, puts the comparing code, tolerance included, in
  `tests/golden/` too, so the scaffold adds a policy ADR,
  `docs/design/YYYYMMDD-HHMM-golden-comparison-beside-its-images.md` with its real ID (Order),
  that amends point 5 and its Enforcement: the comparison and its tolerance live in
  `tests/golden.rs`, beside the directory, and `CODEOWNERS` has a line for that file as well
  as for the directory. Nothing
  becomes less owned, and the Bazel macro and its ADRs stay as they are. That is simpler than
  the other route, an ADR amending ADR-20261204-1031 so that the macro models
  `tests/<dir>/main.rs`, which would change the macro, its test and `bazel/README.md`.
- **The doc-test gap.** Under Bazel a doc test gets none of the pinned driver
  (ADR-20261207-0215), which `taskui_has_no_doc_example` guards for `apps/taskui/src`. The
  scaffold adds `viewer_has_no_doc_example` beside it, in `xtask/tests/bazel_hermetic.rs`,
  for `apps/viewer/src`.
- **cargo deny** covers the new apps on both gate paths (ADR-0001): `deny.toml`'s `exclude`
  gains `viewer` and `viewer-core`, so that `deny_excludes_exactly_the_apps`
  (`xtask/tests/workflows.rs`) holds; `xtask/BUILD.bazel` gives that test the apps' manifests
  as data; the root `BUILD.bazel` checks both apps' manifests against `apps/deny.toml`, as
  `deny_apps` does taskui's, with their `crate_sources` metadata from `MODULE.bazel`.
- **dylint** skips `viewer` by name (ADR-20261217-0002, point 4): `SKIPPED` in
  `xtask/src/dylint.rs` gains it, and `the_lints_skip_only_taskui`, which pins the list and
  takes `viewer` as its linted app, is rewritten as `the_lints_skip_only_taskui_and_viewer`,
  whose planted workspace takes another app as the linted one. The rewrite needs the
  `changes-tests` label (ADR-0033, point 7); the PR asks for it and says why. The Bazel path
  leaves out every app today (`-//apps/...` in `bazel/check.sh` and `bazel/check-full.sh`),
  so `viewer-core` would go unlinted there: both scripts narrow it to `-//apps/taskui/...
  -//apps/viewer/...`, and their comments say so. Then dylint covers `viewer-core` on both
  paths, as ADR-20261217-0002, point 1, relies on.
- **macOS** (ADR-20261217-0004, Enforcement, point 7): `.github/workflows/taskui.yml` gains a
  `viewer (macos)` job beside `taskui (macos)`, and its `paths` widen to the crates the viewer
  builds from: `crates/ndf/**`, `crates/kernels/**`, `crates/reference/**` and
  `crates/base/**`. A workflow of the viewer's own would do as well; extending the existing
  one is less to keep. Renaming the file for all gpui apps would edit
  `xtask/tests/workflows.rs`, which `rustdoc-gate` and `determinism-matrix` own, so it waits for
  #985 after them, which also adds a test that pins the job and its render step.
- **`.github/CODEOWNERS`** gains `/apps/viewer/tests/golden/`, `/apps/viewer/tests/golden.rs`,
  `/apps/viewer-core/tests/golden/` and `/apps/viewer-core/tests/golden.rs`, each for
  `@cxkoda` (ADR-20261217-0002, point 5), and
  `xtask/src/pull_request.rs`'s `real_codeowners_protects_the_documented_paths` gains a file
  in each, so that a lost line fails a test.
- **`bazel/README.md`** stays true: `//:deny_apps` checks all three apps, `viewer`'s tests get
  the pinned driver and fonts too, and the dylint line and section leave out
  `-//apps/taskui/... -//apps/viewer/...`.
- **`xtask/tests/crate_graph.rs`** gains `no_app_depends_on_solver`, in the shape of
  `taskui_does_not_depend_on_xtask`: no app under `apps/` reaches `solver`, directly or through
  another crate. It passes today, so its twin `an_app_that_reaches_solver_is_found` checks the
  same walk on planted metadata, as `an_app_that_reaches_xtask_is_found` backs the xtask check.

Protected: the manifests, `Cargo.lock`, `MODULE.bazel` and its lock, `deny.toml`, `.github/` and
the policy ADR in `docs/design/`. List them in the PR.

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
  each, looked up by index. Each is tested on its own property: the sequential map is
  monotone in lightness, the diverging one symmetric in lightness about its centre. Each table
  stores its entries' CIE L* beside their colours, computed once offline, so no test needs the
  `powf` or `cbrt` that `clippy.toml` bans outside `kernels::math`.
- `raster`: a 2D array of `f64` and a range give a raster of RGBA pixels, one per value. A value
  outside the range is an error, not a clamp. NaN is a bug.
- `svg` embeds a raster as a PNG (`image`) at the data's resolution, not the window's.
- `scene` gains the raster item, a variant of its `Item`, which `plot-scene` leaves out, so
  the task owns `scene.rs` too.
- **The app handles the new variant.** `apps/viewer/src/paint.rs` and
  `apps/viewer/src/snapshot.rs` match every variant of `Item` with no fallback arm, so `viewer`
  does not compile until both handle it. `paint` paints the raster with gpui, from its pixels, at
  its place in the scene; `snapshot` describes it as one line of the text snapshot, with its size
  in values and its place. Each has its test. The task owns no other file of the app, and comes
  after `scalars-view` and before `compare-view` (Order).

### viewer-headless

The viewer renders any state to PNG headlessly (ADR-20261217-0002, point 3), as taskui does.

- **Its text system.** On Linux the headless platform lays text out but draws no glyphs, so
  taskui renders through cosmic-text (`gpui_wgpu::CosmicTextSystem`), elsewhere through the
  platform's own. Both are passed to `HeadlessAppContext::with_platform` as an
  `Arc<dyn PlatformTextSystem>`. tidy's `kernel-indirection` bans `dyn` outside xtask, and
  excuses it only in `apps/taskui/src/headless.rs`'s `text_system` (ADR-20261204-1111).
  Writing the code so that the type is inferred and no `dyn` appears would be a route round
  the check, so the plan does not take it.
- **So the task proposes the exception openly:** a row of `INDIRECTION_EXCEPTIONS`
  (`xtask/src/tidy/rust_source.rs`) for `apps/viewer/src/headless.rs`'s `text_system`, and a
  policy ADR, `docs/design/YYYYMMDD-HHMM-viewer-text-system-indirection.md` with its real ID
  (Order), that amends ADR-20261204-1111 and says why. That loosens a rule, so the maintainer
  decides by approving the PR or closing it (AGENTS.md, When a check fails). `rustdoc-gate` owns
  `rust_source.rs` too, and waits for this task (Order). If the maintainer refuses, the task is
  released and the plan changes, `rustdoc-gate`'s place included.
- `viewer::headless` renders a window with a fixed label to PNG. On Linux,
  `a_fixed_label_renders_at_the_window_size` checks the size and that the label's pixels are
  drawn; a render of one colour is an error. `main.rs` gains the command that renders a state
  to a file, and `taskui.yml`'s `viewer (macos)` job runs it and uploads the PNG, exiting
  non-zero on a failure or an image of one colour, as taskui's job does.

Protected: `docs/design/` and `.github/`; `rust_source.rs` is a rule path, so the
change is a ratchet `edit`.

### viewer-shell

The app around scenes, the agent driver and SVG export.

- `paint`: paints a scene with gpui (paths, quads, text), measuring text with gpui's text system.
  Raster images come with `heatmap`, which adds their item.
- `script` and `snapshot`: the agent interface of ADR-20261201-2115, point 5, as taskui has it:
  a script of actions, the state as JSON, a text snapshot, and a headless PNG of any state.
- `export`: an action that writes the current scene as SVG through `viewer_core::svg`.
- `app`: the state and the view switcher, with no view yet but a test scene.

It opens no window on a screen: `viewer-window` does.

### viewer-window

`viewer open [<script>]` opens the app's view, `viewer::window::AppView`, in a window on a Wayland
desktop (#1052, whose PR says `Fixes #1052`). The code owner ruled there: gpui's `wayland` feature
only, `x11` when somebody needs it, and this task right after `viewer-shell`.

- **Precondition: the agents' machine has the C library's development package.** Dave installs
  Ubuntu's `libxkbcommon-dev` there. **The task does not set `passes` before that:** the task
  runs `cargo xtask task test` first, which runs `cargo nextest list --workspace`
  (`xtask/src/task/acceptance.rs`) and so links every test binary of the workspace, the two
  apps' included. On 2026-12-22 `cc -lxkbcommon` failed on that machine; a C++ compiler was
  there.
- **The home runner needs no change.** While `NAMI_BAZEL_RUNNER` is set, `check-pr` runs the
  same command in the job `gate (bazel)`, after Bazel but through cargo, so Bazel's pinned
  packages do not help it. Its image already installs `libxkbcommon-dev` and `build-essential`,
  which brings `g++` (`image/build-lower.sh` in the maintainer's setup of the host, which is not
  in this repository), so neither the image nor that job gains an install step.
- **The command.** With a script it first runs the script's actions, as `viewer run` does but
  writing no step files, and opens the window on the state they leave. An `export` with a
  relative path writes below the directory that the command was started in. So a view whose runs a
  script names, such as `profile-view`, shows in a window with no change to the command. The
  process ends when the window is closed.
- **The window's size and the state's stay the same.** The window opens at the state's size. Each
  time it is resized, the view does `Action::Resize` with the new size of its content, in whole
  logical pixels (`Context::observe_window_bounds`, `Window::viewport_size`), so that the scene is
  laid out again for it and the state's JSON says what the window shows.
- **No display is an error, never a headless run.** gpui's `gpui_platform::application()` starts
  headless when the environment names no display server, and then opens a window that nobody
  sees. So on Linux the command takes `gpui_platform::linux(WindowingModes::WAYLAND)`, which
  allows no headless start. That one panics when it cannot connect, so a new module,
  `viewer::display`, checks first and returns an error: `WAYLAND_DISPLAY` is unset or empty, or
  nothing answers on its socket. The message names the variable or the socket, says that X11 is
  not supported, and names `viewer render` and `viewer run` for use without a display. The
  command prints it and exits non-zero. On macOS gpui needs no feature and the command opens
  gpui's own window; nothing in CI checks that.
- **The manifest.** `apps/viewer/Cargo.toml` adds `wayland` to the features of `gpui_platform`. It
  is not a feature of `viewer`'s own that a person turns on: tidy's `cargo-feature` bans those,
  because no gate would build the code behind one.
- **The C libraries.** Bazel, and cargo with `--workspace`, resolve one feature set for the whole
  workspace, so on Linux those builds give `taskui` the feature too. Both apps then have three
  new crates that need something of the system or of the toolchain:
  - `xkbcommon` links the system's `libxkbcommon`. Bazel: `MODULE.bazel` pins `libxkbcommon0` and
    `libxkbcommon-dev` in `c_toolchain`'s `sysroot_packages`, for the link, and `libxkbcommon0`
    in `taskui_tools`, which the GUI apps' tests load from. Cargo: the step that installs Mesa's
    packages, in two jobs of `ci.yml` and one of `post-merge.yml`, installs `libxkbcommon-dev`
    too, and the name joins the `packages` of `mesa-cache`. Any other machine that builds the
    apps through cargo needs the package too (the precondition above).
  - `yeslogic-fontconfig-sys` stops the build without fontconfig's development files, unless
    `RUST_FONTCONFIG_DLOPEN` is set: then it links nothing. gpui uses only `font-kit`'s font
    matching here, which never opens the library. The variable is set in `[env]` of
    `.cargo/config.toml` and in a `crate.annotation` of `MODULE.bazel`.
  - `freetype-sys` links the machine's `freetype2` where `pkg-config` finds it, under Bazel too,
    and else compiles its own C sources with a C++ compiler. `FREETYPE2_NO_PKG_CONFIG`, set
    where `RUST_FONTCONFIG_DLOPEN` is, makes every build do the second. It then asks for
    `libstdc++`, which the pinned C toolchain lacks and the sources do not need: a
    `crate.annotation` sets `CXXSTDLIB` to empty for Bazel.

  The texts that describe these pins stay true: `bazel/README.md`'s table names the new
  packages, and that `xkb-data`, which `libxkbcommon0` depends on, is left out because no test
  reads it; `bazel/debs.bzl` says that `sysroot_packages` holds more than the C library's; and
  `mesa-cache`'s description names the library.
- **What the code owner is asked.** ADR-20261201-2115, point 2, allows gpui's transitive
  dependencies in an app, `xkbcommon` among them. No ADR speaks of the system library that such
  a crate links. The nearest, ADR-20261204-1031, point 2, and ADR-20261207-0215, point 2, allow
  pinned downloads that are never linked into a nami crate. The PR says plainly that
  `libxkbcommon` is linked into the two apps, and into no crate under `crates/`, for the code
  owner to approve with `MODULE.bazel`.
- **The dependencies.** On 2026-12-22 the feature added 29 packages to `Cargo.lock`, all from
  crates.io, and `apps/deny.toml` passed unchanged: no new licence and no new source. The PR
  lists the packages that it adds. If `cargo deny` then asks for more, the PR adds that to
  `apps/deny.toml` and says so.

**What the tests prove, and what they do not.** CI has no display, so no test there opens a window
on a screen, and none may claim it. These run headlessly, and are compiled on Linux only: macOS
has no Wayland display to refuse, and the last one would open a real window there:

- `a_missing_wayland_display_is_refused_by_name` and
  `a_display_that_does_not_answer_is_refused_by_its_socket` give `viewer::display` an environment
  as values: no display, an empty one, and a socket that nobody listens on.
- `the_window_opens_at_the_size_of_its_state` and `a_resized_window_resizes_the_state` open the
  view through the command's own function on gpui's test platform (`TestAppContext`), then
  resize that window and read the state.
- `a_script_sets_the_state_the_window_opens_with`, through the same function and platform, gives
  the command a script that resizes the state, and reads that size from the state of the window
  that opens. Then it gives a script whose action fails, a size with no room for a scene: the
  command returns the script's error, and no window is open.
- `open_without_a_wayland_display_exits_with_the_error`, in `apps/viewer/tests/open_window.rs`,
  runs the binary with `DISPLAY` set and no `WAYLAND_DISPLAY`: it exits non-zero with the error,
  and does not go on headlessly.

**By hand,** a person on a Wayland desktop checks the rest, and the PR says who did, on which
compositor and with what result: the window appears with its text and scene; dragging its edge lays
the scene out again, without stretching it; a click on the switcher's tab works; closing the
window ends the process with exit code 0; and `env -u WAYLAND_DISPLAY viewer open` prints the
error. An agent that has no desktop asks the maintainer for this check in the PR.

**Approvals,** the code owner's, on the one PR: `apps/viewer/Cargo.toml`, `Cargo.lock`,
`MODULE.bazel` and its lock, `.cargo/config.toml`, `ci.yml` and `post-merge.yml` in
`.github/workflows/`, `.github/actions/mesa-cache/action.yml`, and `apps/deny.toml` only if
`cargo deny` asks for more. `bazel/README.md` and `bazel/debs.bzl` have no owner
(ADR-20261222-1353). The package of the precondition is asked for when the task starts, not when
its PR is ready. The PR lists the new packages of `Cargo.lock` and the pinned Ubuntu
packages. The task plans no policy ADR; if the code owner wants one for the linked system
library, the same PR adds it.

Out of scope: X11; several windows; remembering the window's place.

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
- `request`: a profile along the run's active axis (x, y or z, the one whose cell count is
  above 1) of one variable at one time; a run with more than one active axis is refused by name
  in V1. It takes the samples the view asks for, and it
  maps over the blocks that the profile touches and concatenates their interior values. With
  fewer samples than cells it returns the samples asked for, each the average of whole cells,
  so that bytes grow with pixels, not cells. A sample's sum takes each block's partial with
  `kernels::reduce::sum_compensated`, then sums the partials in the tree's order (point 2).
  A sample inside one block is the same with one block or several, since profiles concatenate
  exactly; a sample across a block boundary is the tree-order sum of the blocks' partials,
  tested on data where that differs from one flat sum. Answers write as JSON with a hash
  of their data.
- `field`: the lookup order of point 4: a stored variable first; derivations (none for
  advection); otherwise unavailable, naming the missing inputs.

Tests write outputs with `ndf`'s writer, with one block and with several, so they need no
solver.

### profile-view

The profile view: a time slider over the output times, several runs overlaid, each drawn as
steps, one legend entry per run. It adds the first golden PNG, on Linux with lavapipe only, with a
tolerance: the render tests are compiled out on macOS, as taskui's are, so macOS keeps no
golden images. The comparison and its tolerance are the integration test
`apps/viewer/tests/golden.rs`, the image is in `apps/viewer/tests/golden/`, and
`apps/viewer/BUILD.bazel`'s `data` gains the image. All but the BUILD line is code-owned, so
the task waits for the code owner.

### reference-exact-public

Make `reference::advection::exact_cell_averages` and its types `Profile` and `Shape` public
(point 3), with docs that state every limit the function asserts, so that a caller can refuse
bad input as an error before it reaches an assertion: a cell count that is a power of two from
4 to 2²⁰; a shift of magnitude at most 1, not in (−1/(2N), 0); a rotation below the cell count;
and a pulse that starts in [−1, 1), ends after it starts and at most at 1, and has a width of
at most 1 and at least 8ε.

- `Profile`'s fields `shape` and `rotation` become public too, so that another crate can build
  one, and `Shape`'s variants are public with it.
- `Shape`'s doc says today that it "is private to `reference`: a scheme receives only cell
  averages, so it cannot evaluate the exact solution". That stops being true, so the doc is
  rewritten: the viewer's producers evaluate it (ADR-20261217-0004, point 3), and a scheme
  still receives only cell averages, since neither `kernels` nor `solver`'s library depends on
  `reference` (`solver` uses it only in its tests).
- Nothing else in `reference` changes, and no threshold.

The test `crates/reference/tests/public_api.rs` builds a `Profile` and calls the function from
outside the crate, so it fails to compile while any of them is private.

Protected: `crates/reference/`.

### producer-advection

Producers (point 3) and the first one.

- `accepts(definition)` reads the index's `[problem]`, `[problem.parameters]` and `[mesh]` and
  refuses, naming the key or the limit: a parameter it does not cover, a value it cannot
  reproduce, a domain other than [0, 1), and a cell count that is not a power of two from 4 to
  2²⁰, and pulse bounds outside `reference`'s documented limits (it builds its `Profile` with
  rotation 0, below any cell count it accepts). A problem's name alone selects nothing, and no
  index makes it reach an assertion in `reference`.
- `times()`: any time, or a list. `averages(variable, cells, time)` returns cell averages and
  says whether they are exact or come from quadrature with a bound.
- The advection producer covers `advection.speed`, `advection.profile`, `advection.pulse_start` and
  `advection.pulse_end`, and `mesh.boundary`, periodic; it answers at any time, on the run's own
  cells. Before it calls `reference::advection::exact_cell_averages` it reduces the shift a·t with
  `rem_euclid(1.0)` into [0, 1]; a tiny negative shift gives exactly 1, which the function takes,
  and it passes the run's cell count as the `base::index::CellCount` that the function takes, built
  from `base` (point 3). Its averages equal `reference`'s bit for bit, tested at a time whose shift
  passes one period and with a < 0.

### compare-view

The difference of two answers at one time: a run against a producer, or a run against another
run on the same cells. A time that only one side has is refused (the viewer never interpolates in
time). The norms L1, L2 and L∞ take each block's partial with
`kernels::reduce::sum_compensated`, then sum the partials in the tree's order, with the square
root from `kernels::math::sqrt`, so that the grouping follows the mesh's blocks (point 2). A
test checks that the norms are the tree-order sum of the blocks' partials, on data where that
differs from one flat sum. The view shows the difference and its norms.

### convergence-view

Error against N over runs of one problem at several resolutions, each against its producer at a time
all have, with the order fitted by least squares on log error against log N. The logarithm comes
from `kernels::math`, which has `sqrt`, `min` and `max` but no logarithm today: the task adds a
`log` wrapper over `libm::log` there, with its test. Fewer than two resolutions, runs of different
problems, and a run whose error is exactly 0 (whose logarithm the wrapper's domain assertion
refuses) are refused, each naming the run or the count. It adds logarithmic axes to `axes`, ticked
at powers of ten. Before this task `scene`'s `lay_out` built only linear axes, so the task owns
`scene.rs` too: a plot's `AxisSettings` name each axis's scale, and linear plots come out as before.

### space-time-view

The space-time diagram of a 1D run: one row per output time, in order, each the run's profile
at the view's samples, drawn as a raster with a colourbar. A run that is not 1D is refused.

## Later plans

Each phase is its own plan, written when V1 is done (ADR-20261217-0004, point 10):

- **V2, 2D:** slice heatmaps with a colourbar and a shared range; difference maps; line-outs;
  block outlines; linked panels; in-plane vectors (arrows, streamlines, line integral
  convolution); histograms and phase plots. Derivations of fields start with the first system
  that has them (Euler, M2), with the tests of point 4:
  - the lookup order;
  - the pressure from `f32` Euler variables at M = 2, within its bound 2⁻²⁴(E + 3K + F)/e of
    the `f64` one;
  - each refusal, naming the cell and the fix (open a checkpoint): e ≤ 0, a bound past 1 %, a
    subnormal input, and a zero denominator. A zero may be a value a cast rounded to zero, off
    by at most 2⁻¹⁵⁰: a derivation linear in it carries that as an absolute error in its label,
    such as 2⁻¹⁵⁰/ρ for a velocity.
- **V3, the server:** `viewer-server` answers the same requests over stdin and stdout, started
  through `ssh`; the viewer then always talks to a server, local or remote (point 8). Its first
  task adds the test that the server serves a request over pipes (ADR-20261217-0002, point 6).
- **V4, 3D MHD, after M7:** three orthogonal slices, projections (each pixel summed as point 2
  sums cells), div B (always refused from `f32` faces), the MHD pressure's bound with F from
  the faces' mean magnitudes, a zero face counted as 2⁻¹²⁶, tested with a cell whose field
  reverses, a cell whose faces cancel in `f32`, and a cell with one zero face; field lines,
  isosurfaces, CPU volume rendering. **Many workers wait for a policy ADR** on how workers
  talk (ADR-20261217-0004, point 8; ADR-20261217-0002, point 6): ADR-0039's transport is a
  nami crate that no app may depend on, and its rendezvous listens on a port. V4's plan gives
  its many-worker task a dependency on the task that brings that ADR, and its test that an
  answer other than a volume render is bitwise the same with one or several workers. Until then one
  server reads the whole run.
- **V5, a CLI:** plot specifications in; SVG or PNG, JSON numbers and data hashes out.
