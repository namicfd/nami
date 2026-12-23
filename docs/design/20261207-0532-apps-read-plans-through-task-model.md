# ADR-20261207-0532: Apps read plans through task-model

- Date: 2026-12-07
- Deciders: maintainer (the split agreed on 2026-12-06, "schedule it as the plan has it")
- Amends: ADR-20261201-2115 (point 2, the words "and `xtask`, by path, to read the plans and
  claims with the code that `cargo xtask task` uses")
- Summary: An app reads the plans and claims through the package `task-model`, which has no
  dependencies and is guarded like xtask, and never depends on `xtask`.
- Changed: 2026-12-22, #1103, ruled by the maintainer: `task-model`'s own tests run its git code
  against a stand-in
- Changed: 2026-12-23, #1178, ruled by the maintainer: point 3 and its Enforcement, `task-model/`
  has no code owner but for its manifest (ADR-20261222-1353); the alternative of splitting xtask

## Context

ADR-20261201-2115, point 2, let an app depend on `xtask` by path, so that taskui reads the plans
and claims with the code that `cargo xtask task` uses and the two never drift apart. taskui uses
two types of it, `xtask::task::State` and `xtask::task::claims::Claim`, and tracking-view's
`taskui-model` plans to call the plan loader, the claims listing, `states` and the JSON parser
too. Through them, taskui links the whole xtask library, with `syn` and the rest of the
tooling.

So every xtask edit relinks the GUI app and its tests, under cargo and under Bazel. The remote
cache spike of 2026-12-05 (#545, plan `hermetic-bazel`) measured what that costs: a fresh
runner downloaded 1.57 GB from the cache after an xtask edit and 131 MB without one, and the
GUI stack that taskui rebuilt on top of the new xtask was about half of it. xtask changes in
most pull requests.

## Decision

1. **The task model is a package of its own, `task-model/`.** It holds what
   `cargo xtask task status` computes: the plan loader and its `Task`, the claims listing and
   `Claim`, `State` and `states`, and the JSON parser. It has no dependencies. xtask uses them
   from there and adds the rest: claiming and releasing, and every rule on the plans that tidy
   reports. The loader reports only what keeps it from loading a task, each with the tidy rule
   that names it, and xtask turns those into tidy violations.
2. **An app depends on `task-model`, never on `xtask`.** In ADR-20261201-2115, point 2, the
   words "and `xtask`, by path, to read the plans and claims with the code that `cargo xtask
   task` uses" become "and `task-model`, by path, to read the plans and claims with the code
   that `cargo xtask task` uses". The reason stays the same: an app and `task status` never
   drift apart.
3. **`task-model/` is guarded like xtask.** `task check-pr` and tidy read the plans with it,
   and the ratchet, the AI review and the queue parse JSON with it. So the ratchet runs
   its checks on a change below it, as it does on a change to xtask's core. Like most of `xtask/`,
   it has no code owner, its `Cargo.toml` aside: a change to it merges on the checks and the
   reviewer app's approval (ADR-20261222-1353).

## Enforcement

- Point 1: `task_model_has_no_dependencies` in `xtask/tests/crate_graph.rs` fails if
  `task-model` gains a dependency of any kind.
- Point 2: `taskui_does_not_depend_on_xtask` in the same file fails if any workspace package
  under `apps/`, taskui and every later app, reaches `xtask`, directly or through another
  package, its dev-dependencies included. Under Bazel,
  `bazel_workspace_deps_match_the_path_dependencies` fails if a package's `BUILD.bazel` names
  a workspace package that its `Cargo.toml` does not, such as `//xtask:xtask_lib` left in
  taskui's, which builds fine and keeps the relink.
- Point 3: `real_codeowners_leaves_the_rest_without_an_owner` (`xtask/src/pull_request.rs`) pins
  that `task-model/` has no owner; `task-model/` in the ratchet's `TOOLING_DIRECTORIES`
  (`xtask/src/ratchet/scope.rs`), so that the ratchet runs on a change there; `task-model` among the
  ratchet's scope classes (`TOOLING_CLASSES` in `xtask/src/ratchet/plant.rs`, `CLASS_DIRECTORIES` in
  `xtask/src/ratchet/snapshot.rs`), so that a rule narrowed to spare it meets a planted case;
  the path in AGENTS.md's list of the tooling without an owner; and in the tigerstyle reviewer's
  list of guarded paths (`.claude/agents/tigerstyle-reviewer.md`).

## Consequences

- An xtask-only edit no longer rebuilds taskui's binary or its tests, under cargo or Bazel.
  An edit to `task-model/` still does, and also rebuilds xtask.
- `xtask::json`, `xtask::task::State`, `xtask::task::plan::Task` and the claims listing are
  re-exports of `task-model`'s, so xtask's code and tests use them as before. The git helpers
  stay private to each package: `task-model`'s runs the commands of the listing and of the
  `fetch` and `read_claim` that claiming reuses, and xtask keeps its own for its other git
  commands, so an app gets no general git plumbing.
- `task-model`'s own tests get an empty `PATH` under Bazel (ADR-20261206-1406). The claims listing
  runs the git program that its caller names (`Checkout`): xtask names the `git` on `PATH` and is
  tested with it (`xtask/tests/task_claims.rs`), which gets the pinned git; `task-model`'s own
  tests name a shell script that stands in for git, by its path
  (`task-model/tests/claims_git.rs`), which runs on `/bin/sh`, a base program. The code owner
  chose that on #708, so that `task-model`'s own tests cover its code that runs git.
- The loader no longer checks that a task's ID does not start with `issue-` (ADR-0021): xtask
  does, so that `issue::ID_PREFIX` has one source. taskui reads `main`'s plans, on which tidy
  has run that check before they merged.
- Known gap: nothing but review keeps xtask code out of `task-model` that taskui does not need.
  It has no dependencies, so such code cannot pull in a crate.

## Alternatives considered

- **Keep the dependency on xtask, and split xtask's crate in two inside `xtask/`.** The library
  taskui links would still be reviewed as xtask, but a package in `xtask/` would share its
  directory with xtask's tests and fixtures, and the ratchet's rule paths below `xtask/`. A package
  of its own was also simpler to name in CODEOWNERS, which had a line for each when this was
  decided, and is simpler to name in the crate graph's tests.
- **Copy the few types taskui needs into taskui.** The board could then drift from
  `task status`, which point 2 of ADR-20261201-2115 exists to prevent.
- **Let taskui read `cargo xtask task status` output.** It would run cargo and the xtask binary
  from a GUI and from its tests, which get an empty `PATH` under Bazel.

## Evidence

- The BuildBuddy spike of 2026-12-05 (#545): 1.57 GB downloaded by a fresh runner after an
  xtask edit, against 131 MB without one; the GUI stack rebuilt on top of xtask was about half.
- The pull request of `taskui-task-model` lists what an xtask-only edit rebuilds before and
  after this change, from `bazel build //... --explain`.
