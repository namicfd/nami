# ADR-20261217-0002: Apps for the viewer

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261201-2115 (point 2, an app's direct dependencies; point 5, which apps render
  headlessly); ADR-20261203-0900 (the apps that `cargo xtask dylint` skips by name); and, for
  the file that holds the math functions, ADR-0018 (the `direct-libm` row), ADR-0033 (points 5
  and 10) and ADR-20261206-0045 (point 3)
- Summary: An app may depend by path on the nami crates `ndf`, `reference` and `float` and on
  another app, and on no other nami crate. `math` and `reduce` move from `kernels` into
  `float`. Only apps with a GUI must render headlessly. dylint skips `viewer` by name, as it
  does `taskui`. Every app's stored test expectations are code-owned. A server binary speaks
  only over its stdin and stdout.

## Context

The maintainer wants a data viewer for nami's outputs (planning of 2026-12-16 and 2026-12-17;
the technical ADR on the viewer's architecture in `docs/decisions/`). It is built as apps
(ADR-20261201-2115):

- `viewer-core`, a library and later a server binary with no GUI: reading outputs, requests and
  answers, exact solutions, plot scenes and their SVG;
- `viewer`, the gpui desktop app on top of it.

Five rules stand in the way:

- **Dependencies.** ADR-20261201-2115, point 2, as ADR-20261207-0532 amends it, lets an app
  depend directly on gpui, `image`, `anyhow` and `task-model`, and on nothing else without an
  ADR. The viewer must read outputs through the same code that writes them, the crate `ndf`
  (ADR-20261217-0001). It evaluates exact solutions from the crate `reference`, so that no second
  copy of them exists. And `viewer` uses `viewer-core`.
- **Math and sums.** The first views take square roots for L2 norms and logarithms for a fitted
  convergence order, and later views exponentials for volume rendering. Every one sums over
  cells. ADR-0005 allows these only through `kernels::math` (clippy's `disallowed-methods`,
  tidy's `direct-libm`) and `kernels::reduce` (the dylint lint `nami_float_reduction`), and the
  first point keeps `kernels` out of every app.
- **Headless rendering.** Point 5 makes every app render its states to PNG and run scripted
  actions. `viewer-core` and its server have no window to render.
- **dylint.** ADR-20261203-0900 skips `taskui` by name, because the lints' nightly cannot build
  gpui. `viewer` depends on gpui too.
- **Stored expectations.** ADR-20261201-2115's Enforcement puts taskui's golden images and their
  comparison under the code owner, as test expectations (ADR-0033, point 7), with the line
  `/apps/taskui/tests/golden/` in `.github/CODEOWNERS`. No line covers another app's. The
  viewer's goldens compare with a tolerance (ADR-20261217-0004, point 7), which must not loosen
  unreviewed, and `viewer-core`'s tests compare scenes and SVG with stored snapshots:
  regenerating one to match new output is the honest mistake that owning taskui's goldens
  prevents.

The BuildBuddy spike of 2026-12-05 found that taskui's dependency on `xtask_lib` made every xtask
edit relink the GUI stack, which was about half of the cache traffic. An app that depends on
`solver` or `kernels` would do the same on most milestone PRs.

## Decision

1. **An app may depend by path on the nami crates `ndf`, `reference` and `float`,** in addition
   to the dependencies of ADR-20261201-2115, point 2. It depends on no other nami crate
   directly. `solver` and `kernels` stay out of every app, so their changes never rebuild one:
   none of the three may depend on them, directly or through another crate.
2. **`math` and `reduce` move from `kernels` into a crate `float`.** It is `no_std` without
   `alloc` and depends on `libm` alone. `kernels` re-exports both modules, so every path
   `kernels::math` and `kernels::reduce` stays valid. `float::math` is then the one entry point
   for `libm`, and `float::reduce` holds the float sums. The exact accumulator of ADR-0039 goes
   there when it is written.
   - Where ADR-0018's `direct-libm` row, ADR-0033 points 5 and 10, and ADR-20261206-0045
     point 3 name `crates/kernels/src/math.rs` or `kernels::math`, they mean
     `crates/float/src/math.rs` or `float::math` from then on.
   - Tidy holds `crates/float` to every rule that it holds `crates/kernels` to, so no rule stops
     checking the moved code. ADR-0005's rules do not change.
3. **An app may depend by path on another app.** The dependency points from an app with a GUI to
   one without, never the other way.
4. **Only apps with a GUI render headlessly.** Point 5 of ADR-20261201-2115 applies to an app
   that depends on gpui. An app without one has no window, states or actions to render or
   script: its tests call its API directly. It has the other rules of point 1, and dylint
   covers it.
5. **dylint skips `viewer` by name,** as ADR-20261203-0900 does `taskui`, until the lints move to
   a nightly that builds gpui (`lints-nightly-port`). Clippy, tidy and the tests still cover it.
   No other app is skipped.
6. **Every app's stored test expectations are code-owned.** An app keeps the expectations that
   its tests compare with as files, such as golden images or snapshots of scenes and SVG, and
   the code that compares them, tolerance included, in `apps/<name>/tests/golden/`.
   `.github/CODEOWNERS` has a line for each such directory, as it does for taskui. Expectations
   written in a test's code stay under ADR-0033, point 7.
7. **A server binary speaks only over its stdin and stdout.** A server is an app's binary that
   answers requests for data, such as `viewer-core`'s `viewer-server` (ADR-20261217-0004,
   point 8). It opens no listening socket. The viewer reaches a remote one through SSH, which
   authenticates. It reads only below the directory it is given, and executes nothing that a
   request names. Servers that talk to each other, the viewer's many workers of phase V4, need
   a policy ADR of their own: ADR-0039's transport is a nami crate, and its rendezvous listens
   on a port.

## Enforcement

- Points 1 and 3: every `Cargo.toml` is code-owned, so the code owner reviews each dependency
  of an app, `ndf`, `reference` and `float` (ADR-20261201-2115, Enforcement). Tidy's
  `runtime-dependency` keeps rejecting any nami crate's dependency on an app. `viewer-scaffold`,
  the first task of the plan `viewer`, adds a test to `xtask/tests/crate_graph.rs`, as
  `taskui_does_not_depend_on_xtask` is for xtask, that no app depends on `solver` or `kernels`,
  directly or through another crate.
- Point 2: `float-crate`, a task of the plan `viewer`, moves the two modules and their tests
  unchanged, so their bits cannot change. In the same PR:
  - tidy holds `crates/float` to the rules of `crates/kernels`: `Scope::of_path`
    (`xtask/src/tidy.rs`) gives it `Scope::Kernels`, so that `kernel-shape` keeps checking the
    sums, and `extern-crate-std` (`xtask/src/tidy/rust_source.rs`) keeps it free of `std`;
  - the rules that name `crates/kernels/src/math.rs` name `crates/float/src/math.rs`, with
    their fixtures: `direct-libm` (`xtask/src/tidy/registry.rs`) and `target-cfg`
    (`registry.rs`, `xtask/src/tidy/tokens.rs`);
  - every text that names `kernels::math` or `kernels::reduce` as the way out names `float`:
    - the messages of `direct-libm` and `target-cfg`; of `nami_float_reduction`
      (`lints/src/float_reduction.rs`, `lints/src/lib.rs`) and the blessed
      `lints/ui/float_reduction*.stderr` that quote them; and the reasons in `clippy.toml`;
    - `AGENTS.md` (non-negotiable 7 and the repository map), `docs/TIGER_STYLE.md` (its rules
      on math functions and on `min` and `max`) and `.claude/agents/tigerstyle-reviewer.md`,
      whose reviewers would otherwise block `viewer-core`'s calls of `float::math`;
  - the Bazel build gains `crates/float/BUILD.bazel`, `kernels`' dependency on it, and the
    crate's entries in `MODULE.bazel` and the root `BUILD.bazel`.

  The tidy files, the lint and its UI cases are rule paths, so the task is an edit that the
  reviewer app or the code owner approves (ADR-0022), and rewriting the tests, fixtures and UI
  cases that pin those paths and messages needs the `changes-tests` label (ADR-0033, point 7).
  The manifests, `clippy.toml`, `AGENTS.md`, `docs/TIGER_STYLE.md`, `.claude/`, `MODULE.bazel`
  and the root `BUILD.bazel` are code-owned.
- Point 4: the code owner's review of a new app's `Cargo.toml`, as for point 5 of
  ADR-20261201-2115.
- Point 5: the skip list in `cargo xtask dylint` names each skipped package. `xtask/` is
  code-owned, so adding a name needs the code owner. `viewer-scaffold` adds `viewer` to it, and
  rewrites `xtask::dylint::tests::the_lints_skip_only_taskui` (`xtask/src/dylint.rs`), which
  pins the list to `taskui` and takes `viewer` as its example of a linted app. That rewrite needs
  the `changes-tests` label (ADR-0033, point 7).
- Point 6: `viewer-scaffold` adds the lines `/apps/viewer/tests/golden/ @cxkoda` and
  `/apps/viewer-core/tests/golden/ @cxkoda` to `.github/CODEOWNERS`, which is itself
  code-owned. A later app that stores expectations adds its own line in the PR that creates it;
  the code owner's review of its `Cargo.toml` checks that it does.
- Point 7: review. No check yet: there is no server before phase V3 of the viewer's plan, and
  that phase's task adds a test that the server serves a request over pipes.

## Consequences

- The viewer reads the outputs with the writer's own code, so a change of the format updates
  both in one PR, never in two places side by side.
- `ndf`, `reference` and `float` changes rebuild the viewer. All three change rarely, and
  `reference` is protected.
- The viewer's numbers, a norm or a convergence order, are the same on every platform, as the
  solver's are (ADR-0005).
- The viewer writes its derived fields, such as the pressure from the conserved variables, on
  its own, apart from `kernels`. Each is a few lines per equation system, and a mistake there
  shows in the viewer, never in a run's results.
- A PR that changes a stored snapshot needs the code owner. The viewer's tests assert numbers
  and the structure of scenes where they can, so few PRs do.
- The skip list grows to two names until `lints-nightly-port`. The gap is the same as taskui's,
  and it ends at the same time.

## Alternatives considered

- **The viewer depends on `solver`.** Rejected. Every solver PR would rebuild and relink the GUI,
  and the server would need the solver to build on a cluster.
- **The viewer depends on `kernels`,** for its math, its sums and its derived fields. Rejected.
  `kernels` changes on most milestone PRs, and each would rebuild and relink the GUI, as xtask
  did for taskui.
- **Exempt the apps from ADR-0005's math and sums.** Rejected. The viewer's numbers would then
  differ between macOS and Linux, and an agent's check that compares them would fail on one.
- **A copy of the exact solutions in the viewer.** Rejected. Two copies drift apart, and only
  `reference`'s copy is checked against the references.
- **One app with the GUI and no library.** Rejected. A CLI, a headless renderer and the remote
  server must reuse the core without gpui, which a cluster may not build.
- **A server that listens on a port.** Rejected. ParaView's server warns that it "does not
  encrypt data sent between the client and server"; SSH already authenticates and encrypts.

## Evidence

- The BuildBuddy spike of 2026-12-05: taskui's dependency on `//xtask:xtask_lib` relinked the
  GUI stack on every xtask edit, about half of a run's cache bytes.
- `reference` depends on `base` alone (`crates/reference/Cargo.toml`), and its exact advection
  averages use arithmetic only (`crates/reference/src/advection.rs`).
- `kernels::math` and `kernels::reduce` use nothing else of `kernels`, and only `math` uses
  `libm` (`crates/kernels/src/math.rs`, `reduce.rs`).
- ParaView's client/server documentation on the unencrypted link
  ([ParaView](https://docs.paraview.org/en/latest/ReferenceManual/parallelDataVisualization.html)).
- The maintainer's answers in the viewer planning of 2026-12-16 and 2026-12-17.
