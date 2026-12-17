# ADR-20261217-0002: Apps for the viewer

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261201-2115 (point 2, an app's direct dependencies; point 5, which apps render
  headlessly) and ADR-20261203-0900 (the apps that `cargo xtask dylint` skips by name)
- Summary: An app may depend by path on the nami crates `ndf` and `reference` and on another
  app, and on no other nami crate. Only apps with a GUI must render headlessly. dylint skips
  `viewer` by name, as it does `taskui`. Every gpui app's golden images are code-owned. A
  server binary speaks only over its stdin and stdout.

## Context

The maintainer wants a data viewer for nami's outputs (planning of 2026-12-16 and 2026-12-17;
the technical ADR on the viewer's architecture in `docs/decisions/`). It is built as apps
(ADR-20261201-2115):

- `viewer-core`, a library and later a server binary with no GUI: reading outputs, requests and
  answers, exact solutions, plot scenes and their SVG;
- `viewer`, the gpui desktop app on top of it.

Three rules stand in the way:

- **Dependencies.** ADR-20261201-2115, point 2, as ADR-20261207-0532 amends it, lets an app
  depend directly on gpui, `image`, `anyhow` and `task-model`, and on nothing else without an
  ADR. The viewer must read outputs through the same code that writes them, the crate `ndf`
  (ADR-20261217-0001). It evaluates exact solutions from the crate `reference`, so that no second
  copy of them exists. And `viewer` uses `viewer-core`.
- **Headless rendering.** Point 5 makes every app render its states to PNG and run scripted
  actions. `viewer-core` and its server have no window to render.
- **dylint.** ADR-20261203-0900 skips `taskui` by name, because the lints' nightly cannot build
  gpui. `viewer` depends on gpui too.
- **Golden images.** ADR-20261201-2115's Enforcement puts taskui's golden images and their
  comparison under the code owner, as test expectations (ADR-0033, point 7), with the line
  `/apps/taskui/tests/golden/` in `.github/CODEOWNERS`. No line covers another app's, and the
  viewer's goldens compare with a tolerance (ADR-20261217-0004, point 7), which must not loosen
  unreviewed.

The BuildBuddy spike of 2026-12-05 found that taskui's dependency on `xtask_lib` made every xtask
edit relink the GUI stack, which was about half of the cache traffic. An app that depends on
`solver` or `kernels` would do the same on most milestone PRs.

## Decision

1. **An app may depend by path on the nami crates `ndf` and `reference`,** in addition to the
   dependencies of ADR-20261201-2115, point 2. It depends on no other nami crate directly.
   `solver` and `kernels` stay out of every app, so their changes never rebuild one: neither
   `ndf` nor `reference` may depend on them, directly or through another crate.
2. **An app may depend by path on another app.** The dependency points from an app with a GUI to
   one without, never the other way.
3. **Only apps with a GUI render headlessly.** Point 5 of ADR-20261201-2115 applies to an app
   that depends on gpui. An app without one has the other rules of point 1, and dylint covers
   it.
4. **dylint skips `viewer` by name,** as ADR-20261203-0900 does `taskui`, until the lints move to
   a nightly that builds gpui (`lints-nightly-port`). Clippy, tidy and the tests still cover it.
   No other app is skipped.
5. **Every gpui app's golden images are code-owned.** An app that depends on gpui keeps its
   golden images, and the code that compares a render with them, tolerance included, in
   `apps/<name>/tests/golden/`. `.github/CODEOWNERS` has a line for that directory, as it does
   for taskui.
6. **A server binary speaks only over its stdin and stdout.** A server is an app's binary that
   answers requests for data, such as `viewer-core`'s `viewer-server` (ADR-20261217-0004,
   point 8). It opens no listening socket. The viewer reaches a remote one through SSH, which
   authenticates. It reads only below the directory it is given, and executes nothing that a
   request names.

## Enforcement

- Points 1 and 2: every `Cargo.toml` is code-owned, so the code owner reviews each dependency
  of an app, `ndf` and `reference` (ADR-20261201-2115, Enforcement). Tidy's
  `runtime-dependency` keeps rejecting any nami crate's dependency on an app.
- Point 3: the code owner's review of a new app's `Cargo.toml`, as for point 5 of
  ADR-20261201-2115.
- Point 4: the skip list in `cargo xtask dylint` names each skipped package. `xtask/` is
  code-owned, so adding a name needs the code owner. `viewer-scaffold`, the first task of the
  plan `viewer`, adds `viewer` to it.
- Point 5: `viewer-scaffold` adds the line `/apps/viewer/tests/golden/ @cxkoda` to
  `.github/CODEOWNERS`, which is itself code-owned. A later gpui app adds its own line in the PR
  that creates it; the code owner's review of its `Cargo.toml` checks that it does.
- Point 6: review. No check yet: there is no server before phase V3 of the viewer's plan, and
  that phase's task adds a test that the server serves a request over pipes.

## Consequences

- The viewer reads the outputs with the writer's own code, so a change of the format updates
  both in one PR, never in two places side by side.
- `ndf` and `reference` changes rebuild the viewer. Both change rarely, and `reference` is
  protected.
- The skip list grows to two names until `lints-nightly-port`. The gap is the same as taskui's,
  and it ends at the same time.

## Alternatives considered

- **The viewer depends on `solver`.** Rejected. Every solver PR would rebuild and relink the GUI,
  and the server would need the solver to build on a cluster.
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
- ParaView's client/server documentation on the unencrypted link
  ([ParaView](https://docs.paraview.org/en/latest/ReferenceManual/parallelDataVisualization.html)).
- The maintainer's answers in the viewer planning of 2026-12-16 and 2026-12-17.
