# ADR-20261217-0002: Apps for the viewer

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261201-2115 (point 2, an app's direct dependencies; point 5, which apps render
  headlessly) and ADR-20261203-0900 (the apps that `cargo xtask dylint` skips by name)
- Summary: An app may depend by path on the nami crates `base`, `kernels`, `ndf` and `reference`
  and on another app, and on no other nami crate: the viewer takes its math and sums from
  `kernels::math` and `kernels::reduce`. Only apps with a GUI must render headlessly. dylint
  skips `viewer` by name, as it does `taskui`. Every app's stored test expectations are
  code-owned. A server binary speaks only over its stdin and stdout.
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement of point 4, the skip list has no
  code owner, and a policy ADR for a longer one does (ADR-20261222-1353), and the test that pins it
- Changed: 2026-12-23, #1149, ruled by the maintainer: Enforcement of point 4, the name of the test,
  and that the list also holds the tools (ADR-20261223-0701)
- Changed: 2026-12-25, #1306, ruled by the maintainer: Enforcement of point 4, the skip has ended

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
  copy of them exists, and passes them the typed counts of `base`, such as `CellCount`, that
  their functions take. And `viewer` uses `viewer-core`.
- **Math and sums.** The first views take square roots for L2 norms and logarithms for a fitted
  convergence order, and later views exponentials for volume rendering. Every one sums over
  cells. ADR-0005 allows these only through `kernels::math` (clippy's `disallowed-methods`,
  tidy's `direct-libm`) and `kernels::reduce` (the dylint lint `nami_float_reduction`), and no
  app may depend on `kernels`.
- **Headless rendering.** Point 5 makes every app render its states to PNG and run scripted
  actions. `viewer-core` and its server have no window to render.
- **dylint.** ADR-20261203-0900 skips `taskui` by name, because the lints' nightly cannot build
  gpui. `viewer` depends on gpui too.
- **Stored expectations.** ADR-20261201-2115's Enforcement puts taskui's golden images and their
  comparison under the code owner, as test expectations (ADR-0033, point 7), with the line
  `/apps/taskui/tests/golden/` in `.github/CODEOWNERS`. No line covers another app's. The
  viewer's goldens compare with a tolerance (ADR-20261217-0004, point 7), which must not loosen
  unreviewed, and `viewer-core`'s tests compare scenes and SVG with stored snapshots:
  regenerating one to match new output is the honest mistake that the code owner's line for
  taskui's goldens guards against (taskui stores none yet; they come with
  `taskui-agent-driver`).

The BuildBuddy spike of 2026-12-05 found that taskui's dependency on `xtask_lib` made every xtask
edit relink the GUI stack, which was about half of the cache traffic. Of the 382 commits on
`main` from 2026-12-01 up to 287fe03a (2026-12-16), 221 touched `xtask/`, 40 touched
`crates/solver` and 25 touched `crates/kernels`.

## Decision

1. **An app may depend by path on the nami crates `base`, `kernels`, `ndf` and `reference`,** in
   addition to the dependencies of ADR-20261201-2115, point 2. It depends on no other nami crate
   directly. `solver` stays out of every app: none of the four may depend on it, directly or
   through another crate. An app takes its math functions from `kernels::math` and its float
   sums from `kernels::reduce`, as the solver does, so ADR-0005's rules hold in apps unchanged.
   The viewer's sums live in `viewer-core` (ADR-20261217-0004, point 2), which dylint lints.
2. **An app may depend by path on another app.** The dependency points from an app with a GUI to
   one without, never the other way.
3. **Only apps with a GUI render headlessly.** Point 5 of ADR-20261201-2115 applies to an app
   that depends on gpui. An app without one has no window, states or actions to render or
   script: its tests call its API directly. It has the other rules of ADR-20261201-2115,
   point 1, and dylint covers it.
4. **dylint skips `viewer` by name,** as ADR-20261203-0900 does `taskui`, until the lints move to
   a nightly that builds gpui (`lints-nightly-port`). Clippy, tidy and the tests still cover it.
   No other app is skipped.
5. **Every app's stored test expectations are code-owned.** An app keeps the expectations that
   its tests compare with as files, such as golden images or snapshots of scenes and SVG, and
   the code that compares them, tolerance included, in `apps/<name>/tests/golden/`.
   `.github/CODEOWNERS` has a line for each such directory, as it does for taskui. Expectations
   written in a test's code stay under ADR-0033, point 7.
6. **A server binary speaks only over its stdin and stdout.** A server is an app's binary that
   answers requests for data, such as `viewer-core`'s `viewer-server` (ADR-20261217-0004,
   point 8). It opens no listening socket. The viewer reaches a remote one through SSH, which
   authenticates. It reads only below the directory it is given, and executes nothing that a
   request names. Servers that talk to each other, the viewer's many workers of phase V4, need
   a policy ADR of their own: ADR-0039's transport is a nami crate, and its rendezvous listens
   on a port.

## Enforcement

- Points 1 and 2: every `Cargo.toml` is code-owned, so the code owner reviews each dependency
  of an app, `base`, `kernels`, `ndf` and `reference` (ADR-20261201-2115, Enforcement). Tidy's
  `runtime-dependency` keeps rejecting any nami crate's dependency on an app. `viewer-scaffold`,
  the first task of the plan `viewer`, adds a test to `xtask/tests/crate_graph.rs`, as
  `taskui_does_not_depend_on_xtask` is for xtask, that no app depends on `solver`, directly or
  through another crate. The rules on math and sums need no change: clippy's
  `disallowed-methods` and tidy's `direct-libm` cover every app, and `nami_float_reduction`
  every app but `taskui` and `viewer` until `lints-nightly-port` (point 4).
- Point 3: the code owner's review of a new app's `Cargo.toml`, as for point 5 of
  ADR-20261201-2115.
- Point 4 has ended: `lints-nightly-port` (#1306) moved the lints to a nightly that builds gpui, and
  `xtask::dylint::tests::the_lints_run_on_the_apps` now pins that only the tools are skipped. Until
  then: the skip list in `cargo xtask dylint` names each skipped package. That list has no code
  owner, but a name added to it loosens a check, so it needs a policy ADR (ADR-20261222-1353, point
  2), which the code owner approves.
  `xtask::dylint::tests::the_lints_skip_only_the_tools_taskui_and_viewer` (`xtask/src/dylint.rs`)
  pins the list to the tools, `taskui` and `viewer`, and takes `viewer-core` as its example of a
  linted app.
- Point 5: `viewer-scaffold` adds the lines `/apps/viewer/tests/golden/ @cxkoda` and
  `/apps/viewer-core/tests/golden/ @cxkoda` to `.github/CODEOWNERS`, which is itself
  code-owned. A later app that stores expectations adds its own line in the PR that creates it;
  the code owner's review of its `Cargo.toml` checks that it does.
- Point 6: review. No check yet: there is no server before phase V3 of the viewer's plan, and
  that phase's task adds a test that the server serves a request over pipes.

## Consequences

- The viewer reads the outputs with the writer's own code, so a change of the format updates
  both in one PR, never in two places side by side.
- The viewer's numbers, a norm or a convergence order, are the same on every platform, as the
  solver's are (ADR-0005).
- `base`, `kernels`, `ndf` and `reference` changes rebuild the viewer and relink its GUI:
  about one commit in fifteen touched `kernels` in December 2026, and one in fifty-five
  `base`. If that cost shows, `math` and `reduce` move into a crate of their own, which
  `kernels` re-exports.
- A PR that changes a stored snapshot needs the code owner. The viewer's tests assert numbers
  and the structure of scenes where they can, so few PRs do.
- The skip list grows to two names until `lints-nightly-port`. The gap is the same as taskui's,
  and it ends at the same time.

## Alternatives considered

- **The viewer depends on `solver`.** Rejected. It needs none of the time loop, and the solver
  changes more often.
- **A crate of its own for `math` and `reduce`, out of `kernels`.** Rejected for now. The move
  touches the policy ADRs whose rules name `kernels::math` or `kernels::reduce` (ADR-0005,
  ADR-0018, ADR-0033, ADR-20261206-0045), ADR-0038's crate-graph rule, `AGENTS.md`,
  `TIGER_STYLE.md`, tidy, a dylint lint and the Miri job, to save a rebuild that one commit in
  fifteen causes. It remains the step to take if that rebuild costs too much.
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
- `git log --oneline --since=2026-12-01 287fe03a [-- <path>]`, at the merge base of this ADR's
  PR on `main`: 382 commits, of which 221 touch `xtask/`, 40 `crates/solver`, 25
  `crates/kernels` and 7 `crates/base`.
- `kernels` depends on `base` and `libm` alone, and builds without `std`
  (`crates/kernels/Cargo.toml`, ADR-0038); `reference` depends on `base` alone
  (`crates/reference/Cargo.toml`); `base` depends on no crate (`crates/base/Cargo.toml`).
- `reference::advection::exact_cell_averages` takes a `base::index::CellCount`
  (`crates/reference/src/advection.rs`).
- ParaView's client/server documentation on the unencrypted link
  ([ParaView](https://docs.paraview.org/en/latest/ReferenceManual/parallelDataVisualization.html)).
- The maintainer's answers in the viewer planning of 2026-12-16 and 2026-12-17.
