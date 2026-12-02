# ADR-20261201-2115: Apps may use gpui

- Date: 2026-12-01
- Deciders: maintainer
- Amends: ADR-0001 (its tooling list and the `deny.toml` points of its Enforcement)
- Summary: A desktop app lives in `apps/<name>`, under the same rules as xtask, and may depend on
  gpui from one pinned Zed revision. `cargo deny` checks the apps with their own config and
  everything else with `deny.toml` as before. Every app renders and runs headlessly, so agents
  can test it.

## Context

The maintainer wants a pretty, interactive view of the task tracking: the plans, their
dependencies across plans, and the live claims. `cargo xtask task status` prints one flat line
per task, and the graph already has about 50 tasks in three plans. A static picture of the whole
graph does not scale. nami will also need data-visualisation tools later, and the maintainer
expects to write those with gpui, Zed's GPU-rendered UI framework.

ADR-0001 allows no such dependency: its tooling crates are `syn`, `quote`, `proc-macro2`, plus
whatever the dylint library needs (ADR-0006). `deny.toml` allows the MIT licence, and Unicode-3.0
for `unicode-ident` alone; five crates; crates.io as the only source; and one version of each
crate. gpui brings over 600 crates, Apache-2.0 and other permissive licences, git
sources and duplicate versions. Its crates.io release (0.2.2, October 2025) predates its
headless renderer, so every project that renders gpui headlessly pins a Zed git revision.

Agents write most of nami's code. They cannot see a window, so a GUI they cannot render and
drive headlessly would be built blind.

## Decision

1. **Apps live in `apps/<name>`.** Each is a workspace member with the rules that apply to
   xtask: tidy's tooling scope, the workspace lints, clippy, the dylint lints, and its tests in
   `just check`. No nami crate depends on an app.
2. **Apps may depend on gpui.** That is `gpui`, `gpui_platform` and, on Linux, `gpui_wgpu`,
   from `https://github.com/zed-industries/zed` at one revision pinned with `rev`, with their
   transitive dependencies. Besides gpui, an app may depend directly on `image`, to write PNGs;
   `anyhow`, which gpui's API returns; and `xtask`, by path, to read the plans and claims with
   the code that `cargo xtask task` uses. Any other direct dependency of an app still needs
   an ADR. No `[patch]` is added for gpui.
3. **`cargo deny` checks two graphs.** `deny.toml` checks the workspace without `apps/`, unchanged.
   `apps/deny.toml` checks the apps: the licences that gpui's tree and the trees of the other direct
   dependencies of point 2 use at the pinned revision, listed by name; crates.io and the git
   repositories those trees need, listed by URL; advisories denied; duplicate versions allowed. A
   licence or source that the list does not name fails the check.
4. **Moving the Zed revision is a manifest change.** The code owner approves it (ADR-0008), and
   its pull request reruns both `cargo deny` checks and the apps' tests and headless renders on
   Linux and macOS. The pinned stable toolchain and the dylint nightly must build that revision.
5. **Every app runs headlessly.** It renders any of its states to a PNG without a display, runs
   a script of its actions, and writes its state as JSON and a text snapshot of what it shows
   after each step. CI runs its tests on Linux, with software Vulkan. On macOS, where headless
   rendering works only on the main thread and tests run on worker threads, CI runs the tests
   that do not render and renders through the app's binary.

## Enforcement

`taskui-scaffold`, the first task of the plan `tracking-view`, builds the checks below that are
not in the tree yet: the `members` entry, the second `cargo deny` run, `apps/deny.toml`, its
CODEOWNERS line and the CI jobs.

- Point 1: `apps/*` is in the workspace's `members`, so `just check` and `just dylint` cover
  it; tidy's `runtime-dependency` already rejects any runtime dependency of a nami crate that
  is not `libm` or a crate under `crates/`.
- Points 2 and 3: `just deny` runs `cargo deny --locked --workspace --exclude <each app> check` with
  `deny.toml` and `cargo deny --locked --manifest-path apps/<name>/Cargo.toml --config
  apps/deny.toml check` for each app. A new direct dependency of an app changes its `Cargo.toml`,
  which the code owner reviews (CODEOWNERS: `**/Cargo.toml`); that review is the only gate for it.
  Cargo applies `[patch]` only from the workspace root manifest, which tidy's `dependency-override`
  checks; a `[patch]` in an app's manifest has no effect.
- Point 4: CODEOWNERS on every `Cargo.toml`, `Cargo.lock` and `deny.toml`, and a new line for
  `/apps/deny.toml`, which the root-anchored `/deny.toml` does not cover. A line for
  `/apps/taskui/tests/golden/` puts that app's golden images and their comparison under the code
  owner, as test expectations (ADR-0033, point 7). No CODEOWNERS line covers the rest of
  `apps/`.
- Point 5: on `ubuntu-latest`, `just check` runs each app's tests with Mesa's software Vulkan; on
  `macos-latest`, a job runs the tests that do not render and the app's headless render through its
  binary. A new app adds a `Cargo.toml`, so the code owner reviews it, and with it whether it has a
  headless mode; no tidy rule checks that.

## Consequences

- `Cargo.lock` grows by about 6,400 lines, and a cold build of the app adds about 30 seconds on
  a 32-core machine and several minutes on a CI runner. Caches make later builds fast.
- gpui is pre-1.0 and changes its API between revisions. Moving the revision may need app
  changes, and gpui needs a recent stable Rust, so the toolchain pin and the gpui revision move
  together.
- The dylint lints run on a nightly that must be at least as new as the stable that the pinned
  Zed revision needs. Moving that nightly also moves the nightly rustfmt (ADR-0033, point 6).
- gpui's accessibility tree is inactive in a headless window, so the apps write their own text
  snapshot for agents.
- nami's runtime dependency policy is unchanged: the apps are tooling.

## Alternatives considered

- **A web UI (TypeScript, React Flow).** The quickest way to a polished graph, but it brings a
  Node toolchain that nami needs for nothing else, and the later data-visualisation tools would
  not share its code.
- **A static SVG or Mermaid graph from xtask.** No dependencies, but static, and overwhelming
  as the graph grows.
- **A Paseo plugin.** Plugins may use only React Native's basic views, without a graph library,
  and their code would sit outside nami's checks.
- **A separate workspace for the apps,** like `lints/`. It isolates the build, but then the
  apps would not follow the same rules as the rest of the repository, which the maintainer
  wants.
- **A third-party gpui fork from crates.io.** It avoids the git source, but trades Zed's own
  code for a fork with one maintainer.
- **Adding gpui's crates to `deny.toml`'s allow-list.** Over 600 names, duplicate versions and
  new licences would loosen the policy for nami's own crates as well.

## Evidence

- The spike `spike/taskui` (2026-12-01) built a mock task board with gpui at Zed revision
  `e09d1f018fca98faff8e8eb3c8beddf9d29e2231` and rendered it to a PNG with
  `HeadlessAppContext`, with no X or Wayland display, in 0.4 to 1.2 seconds. Mesa's software
  Vulkan produced the same pixels.
- In that spike, `cargo deny` over the whole workspace reported 522 crates not allowed, 63
  rejected licences, 34 duplicates, 17 git sources and 11 wildcards. With the app excluded,
  `deny.toml` passed unchanged. The tree's licences are Apache-2.0, Unicode-3.0, BSD-2-Clause,
  BSD-3-Clause, ISC, Zlib, CC0-1.0, BSL-1.0 and MPL-2.0 (`cbindgen`, at build time), or
  alternatives that include one of them.
- On the maintainer's MacBook, the spike's binary rendered the same board, labels included, from
  `main` on the main thread. It built with gpui's `runtime_shaders` feature: without it, the
  build needs Xcode's `metal` compiler, which the Command Line Tools lack.
- Zed's `[patch]` entries were not needed: without them the spike built and rendered the same
  pixels.
- Linux's generic headless platform lays text out but draws no glyphs; the spike draws text
  with `gpui_wgpu::CosmicTextSystem`.
- The dylint nightly, `nightly-2026-08-20`, cannot compile `gpui_macros`, which uses
  `str::trim_prefix`, unstable in that nightly.
- Zed's `main` pins Rust 1.100.0, the same as nami.
- Zed merged headless Linux rendering on 2026-09-25
  ([zed#64718](https://github.com/zed-industries/zed/pull/64718)). On macOS, headless rendering
  must run on the main thread ([zed#67713](https://github.com/zed-industries/zed/issues/67713)).
