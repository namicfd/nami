# Tracking view: a desktop board of the plans and claims

## Goal

The maintainer wants to see the task tracking at a glance and explore it: every plan, the
dependencies within and across plans, and who holds which claim. `cargo xtask task status` prints
one flat line per task, and the graph will keep growing. This plan builds `apps/taskui`, a gpui
desktop app for Linux and macOS (ADR-20261201-2115).

The app reads what `task status` reads: the plans and `tasks.json` files, and the claim branches
`task/<id>` with their claim commits (ADR-20261129-1827). It does not read pull requests or issues
yet, and history (when each task passed) comes later.

Agents build and test it, and they cannot see a window. So every state the app can show also
renders headlessly to a PNG, every action it takes also runs from a script, and after every step
it writes its state as JSON and a text snapshot of what it shows. That comes first, in
`taskui-scaffold` and `taskui-agent-driver`, before the interactive board.

The spike `spike/taskui` holds the working headless render this plan starts from: the
manifest lines, the `HeadlessAppContext` setup, and the Linux text system.

**Order.** `taskui-scaffold` changes the root `Cargo.toml`, `Cargo.lock`, the `justfile` and
`ci.yml`. Strict-rust tasks up to `rustdoc-gate`, M0's `m0-scaffold` and the guardrails task
`determinism-hash` own those too, and tidy requires that tasks which may run at the same time own
disjoint paths. Strict-rust is built in order before M0 (maintainer, 2026-11-28). Until
2026-12-02 nothing of it or of M0 waited for this plan, and the scaffold waited for
`determinism-hash`. On 2026-12-02 the maintainer moved taskui forward (start the scaffold as soon
as possible), and the scaffold joined the strict-rust line after `lints-signatures-division`,
with the maintainer's fallback (2026-12-02): if the scaffold stalls, it is taken out of the
line, so that strict-rust and M0 continue. It stalled the same day, because no dylint nightly
builds gpui with the lints' source unchanged (#288), and the fallback took it out of the line.
The plan gained a first task, `lints-nightly-port`, which moves the lints to such a nightly and
ports their source. Later on 2026-12-02 the maintainer decided on #288 (option (a')):
"`lints-nightly-port` and then `taskui-scaffold` go into the line right after
`lints-signatures-division`. I accept that strict-rust, guardrails and M0 slip by these two
tasks. The same fallback applies: if either stalls, take it out of the line again."

The port stalled on 2026-12-02 (#309): on `nightly-2026-10-01` the lints build, but 5 of the 15
UI cases change, 2 of them from the compiler's output alone, so its condition that every UI case
passes unchanged cannot hold. By that fallback both tasks left the line again.

The maintainer then decided on #309 (2026-12-03): "(b) now, (a) as the final goal. For now the
lints stay on the current nightly and `just dylint` skips `apps/`, so taskui can proceed without
the port. The goal remains (a): one nightly for the lints and the apps, for consistency across
code and tooling; the wider port is done properly later, without weakening any lint (in
particular `nami_recursion` under the new trait solver), with its own PR for the changed
expected outputs." So the scaffold no longer waits for the port, and it goes back into
strict-rust's line, as on 2026-12-02 before the port existed:

- **The line.** `lints-signatures-division` ── `taskui-scaffold` ── `naming-rules`. Every later
  task of strict-rust, M0's `m0-scaffold` (through `assertion-comment-shape`), and the guardrails
  tasks from `usize-alias` on (through `review-tag-ratchet`), `determinism-hash` included, wait
  for the scaffold, and so for the code owner's approval of it. They start one task later than
  before; the maintainer accepted a slip of two tasks on #288, and this is one.
- **The scaffold** keeps the lints on `nightly-2026-08-20`, which cannot build gpui, so
  `cargo xtask dylint`, and with it `just dylint`, skips `taskui`. ADR-20261201-2115 says
  `just dylint` covers every app and the dylint nightly builds the pinned Zed revision, so the
  scaffold's PR adds a policy ADR that amends it for the time until the port (see its section).
  `lints-signatures-division`, which shares the root `Cargo.toml` and `xtask/src` with it, comes
  before it. Every other open task that shares a path with it comes after it: this plan's later
  tasks, and through `naming-rules` the strict-rust tasks that own the root `Cargo.toml`,
  `xtask/src`, the `justfile`, `ci.yml`, `xtask/tests/workflows.rs` or `docs/design`
  (`naming-rules`, `assertion-comment-shape`, `test-integrity`, `miri`, `bans-and-file-rules`,
  `rustdoc-gate` and `determinism-matrix`), M0's `m0-scaffold` (`Cargo.lock`), and guardrails'
  `determinism-hash` (`ci.yml`, `xtask/tests/workflows.rs`).
- **The taskui tasks after the scaffold** own only `apps/taskui/src` and `apps/taskui/tests`, and
  `taskui-agent-driver` also the three files that its golden test needs (its section). The
  strict-rust tasks whose rules check code, `naming-rules` to `rustdoc-gate` except
  `test-integrity`, `miri` and the two dylint tasks (whose lints skip `taskui` until the port),
  own `apps/taskui/src` and `apps/taskui/tests` too, to fix their rules' firings there, so
  `taskui-model` waits for the last of them, `rustdoc-gate`; the taskui tasks then run beside the
  rest of strict-rust. Since 2026-12-05 `rustdoc-gate` waits for M0's code tasks, and since
  2026-12-07 for all of them, `m0-style-guide` included, through guardrails' `determinism-hash`
  and `alloc-after-init`, so `taskui-model` waits for them too (the strict-rust plan says why).
- **`lints-nightly-port` is goal (a),** and stays out of the line: nothing waits for it. It owns
  `lints/src` and `lints/ui`, as do open tasks of strict-rust (`naming-rules`, `same-type-params`,
  `test-cheat-lints`) and guardrails (`usize-alias`, `recursion-cross-crate`), and none of them
  may wait for this plan, so it waits for the last of them, `recursion-cross-crate`. When it
  runs the lints on `taskui` again it fixes their firings there, so it also owns
  `apps/taskui/src` and `apps/taskui/tests` and waits for the last taskui task, `taskui-live`.
  #309 stays open as its tracking issue.
- **How long dylint skips `taskui`:** from the scaffold's merge to the port's, through the four
  later taskui tasks and the rest of strict-rust and guardrails up to `recursion-cross-crate`.
  This is not a short gap: the maintainer chose it on #309 ("the wider port is done properly
  later"), and the scaffold's policy ADR records it. Meanwhile the root toolchain's clippy, with
  the workspace lints, and tidy still check `taskui`.
- **If the scaffold stalls,** a plan change takes it out of the line again, so that
  strict-rust, guardrails and M0 continue, and `naming-rules` waits for
  `lints-signatures-division` again.

**Who approves.** `lints-nightly-port` waits for the code owner: it changes the lints' toolchain,
manifests, source and expected outputs. `taskui-scaffold` waits for the code owner: it changes
manifests, `deny.toml`, CI and policy (its ADR). The source under `apps/taskui/` has no code owner, so the later tasks merge
on the AI review, as long as they leave `apps/taskui/Cargo.toml`, the golden images in
`apps/taskui/tests/golden/` and their comparison, `apps/taskui/tests/golden.rs`, alone. The
scaffold therefore adds every dependency the plan needs.

| # | Task | What it adds | Approval |
|---|---|---|---|
| 1 | `taskui-scaffold` | the app, the `deny.toml` split, CI on Linux and macOS, dylint skips `taskui` (policy ADR) | owner |
| 2 | `taskui-model` | the board model, its JSON state, the layout | AI review |
| 3 | `taskui-agent-driver` | `taskui shot`, `taskui script`, the text snapshot, a golden image | owner (its golden image and comparison) |
| 4 | `taskui-board` | the interactive board | AI review |
| 5 | `taskui-live` | live refresh, the now view, search, the critical path | AI review |
| 6 | `lints-nightly-port` | one nightly for the lints and the apps, dylint on `taskui` again | owner |

## Rules for every task

- **The app follows xtask's rules:** tidy's tooling scope, the workspace lints, clippy and the
  dylint lints. No `#[expect]` without a real reason.
- **State is plain Rust, drawing is gpui.** The model, the layout, the actions and the snapshot
  are plain Rust with plain tests. gpui code only draws the model and turns input into actions.
  Most tests need no window.
- **Every user action is an `Action` value** that a script can run exactly as a click does.
- **Every visible element has a stable id,** the task ID or the plan name, so the text snapshot
  and the scripts can name it.
- **Judge a run by its exit code,** never by reading its output: `taskui shot` and
  `taskui script` exit non-zero on any failure.
- **A strict-rust lint that fires in `apps/taskui`** is fixed there by the strict-rust task,
  like its firings anywhere else. The dylint lints skip `taskui` until `lints-nightly-port`
  (#309), which fixes their firings there.

### taskui-scaffold

Three parts, each in commits of its own. The lints stay on `nightly-2026-08-20`, which cannot
build gpui (`str::trim_prefix` is unstable there), so dylint skips `taskui` until
`lints-nightly-port` (maintainer, #309, 2026-12-03).

#### The app and the deny split

- `apps/taskui`: a library and a binary. The manifest depends on `gpui` and `gpui_platform`
  (features `test-support`, `font-kit` and `runtime_shaders`: without the last, macOS needs
  Xcode's Metal compiler to build, and the Command Line Tools lack it), `gpui_wgpu` on Linux
  (feature `test-support`), all
  from `https://github.com/zed-industries/zed` at one `rev`; `image` with only `png`; `anyhow`,
  which gpui's API returns; and `xtask` by path, for the plans and claims. These are the direct
  dependencies that ADR-20261201-2115 point 2 names, and every one the plan needs.
- The root manifest's `members` gains `apps/*`. No `[patch]`.
- `apps/deny.toml`, per ADR-20261201-2115 point 3, with the licences and git repositories that
  `cargo deny` reports for the pinned revision named one by one. `just deny` runs both checks.
- `.github/CODEOWNERS` gains `/apps/deny.toml`, and `/apps/taskui/tests/golden/` for the golden
  images of `taskui-agent-driver`.
- `headless.rs`: `render(board, size) -> RgbaImage` through `HeadlessAppContext` with
  `gpui_platform::current_headless_renderer()`. On Linux the text system is
  `gpui_wgpu::CosmicTextSystem`: the generic headless platform lays text out but draws no
  glyphs. Fonts come from the system for now.
- The binary renders a fixed board of three lanes to the PNG path it is given. That board is
  plain data, so a test checks it without rendering, on macOS too.

#### dylint skips `taskui`, by a policy ADR

- **A policy ADR comes first,** in a commit of its own in the scaffold's PR
  (`cargo xtask adr new --policy`), so the skip never lands without it. It records the
  maintainer's decision on #309 (2026-12-03) and amends ADR-20261201-2115 for the time until
  `lints-nightly-port` merges: point 1 and its Enforcement line (`just dylint` covers every
  app), point 4 (the dylint nightly builds the pinned Zed revision) and the Consequences line on
  the nightly. It names the skipped members, says the skip ends when the port lands, and, if
  the port is released instead, that the skip stays until the maintainer decides again on #309.
  It lists the checks that still cover the skipped members. The PR lists it under
  `Rule changes`, as a loosening.
- `cargo xtask dylint`, which `just dylint` runs, leaves out the members the ADR names, by
  name: `taskui`, so neither the lints' nightly nor the dylint driver builds gpui. A member it
  does not name, under `apps/` or not, is linted, so a later app is skipped only by a change to
  that list. Only that command changes: the root toolchain still builds, tests and lints
  `taskui` with clippy, and the other members are linted as now.
- The skip is written out in the command's arguments, and a test pins it. A failure of the
  lints' nightly on gpui is never tolerated instead.

#### CI

- The `ci` workflow builds and tests on Linux as now; the app comes with the workspace. Its
  Vulkan is Mesa's software driver, installed by the job if the runner lacks it.
- `.github/workflows/gpui-apps.yml` holds a `taskui (macos)` job on `macos-latest`. It runs
  `bazel/bazel.sh test --config=ci //apps/taskui/...`, where the tests that render are compiled only
  off macOS: on macOS, headless rendering panics off the main thread, and every test runs on a
  worker thread (zed#67713). Then it builds the app and runs the binary, which renders on the main
  thread (zed#67713), and checks that the PNG exists and is not one colour. The maintainer's MacBook
  rendered the spike's board this way, labels included. The job, its test and the `cfg`s are gone
  since (ADR-20261231-1643): the tests run on Linux only.
- **The acceptance tests read the workflows the scaffold changes,** in
  `xtask/tests/workflows.rs`, as strict-rust's rule asks of a CI task. The scaffold comes before
  every other open owner of that file in the line, so it creates the file, and strict-rust's
  `test-integrity` adds its own tests to it.

Acceptance: `a_shot_draws_every_label` renders a board, then the same board with empty labels, and
fails unless the two images differ inside every card's label area, which catches the missing glyphs.
`a_shot_has_the_window_size` checks the image size against the window size and scale. Both render,
so they are compiled only off macOS. `the_fixed_board_has_three_lanes` renders nothing and runs on
macOS too, so the macOS job always runs a test. `the_macos_job_runs_the_tests_and_the_binary` reads
`gpui-apps.yml` and fails unless its `taskui (macos)` job runs on `macos-latest`, runs
`bazel/bazel.sh test --config=ci //apps/taskui/...`, and runs the binary and checks that its PNG was
written. `ci_installs_software_vulkan` read `ci.yml` and failed unless the job that tests the
workspace installed Mesa's software Vulkan driver; #1174 removed it with the cargo jobs.
`the_lints_skip_only_taskui`, now `the_lints_skip_only_the_tools_taskui_and_viewer`, builds the
arguments `cargo xtask dylint` passes, and fails unless it leaves out exactly the packages that
its name lists.

Out of scope: the real task data (`taskui-model`), any interaction, and moving the lints to a
nightly that builds gpui (`lints-nightly-port`).

### taskui-model

After `taskui-task-model` (plan hermetic-bazel) merges, taskui depends on `task-model`, not
xtask: read every `xtask::...` below as `task_model::...`. taskui's tests run with an empty
`PATH`, so the fixture gives its claims as data, not as git branches; `claims::list` itself is
tested in `xtask/tests/task_claims.rs`.

- `model.rs`: a `Board` of plans and tasks, built from `xtask::task::plan::load`,
  `xtask::task::claims::list` and `xtask::task::states`, so done, claimed, ready and blocked never
  drift from `task status`. `states` does not say which branches a blocked task can stack on: `task
  status` works that out in a private function, so the model computes it itself (every unfinished
  dependency is claimed), and the fixture test pins it. Each task: ID, title, plan, dependencies,
  state (done, claimed with holder, session and age, ready, blocked on which tasks, can stack on
  which branches), owner paths, acceptance tests and its `### <id>` section from `plan.md`.
- `taskui state` prints the board as JSON, with the same fields. The writer is written by hand
  with `xtask::json::quote`, since the plan adds no serialisation crate.
- `layout.rs`: a layered layout of the dependency graph. A task's layer is one more than its
  deepest dependency; tasks keep their plan as a lane; within a layer, an ordering pass reduces
  edge crossings with a fixed number of sweeps. Loops are bounded, with no recursion; the output
  is a pure function of the board.

Acceptance: `states_match_a_hand_written_fixture` builds a board from a fixture tree of plans and
claims given as data and compares it with states written out by hand: ready, claimed with its
holder and session, blocked on named tasks, and can stack on a named branch. It also pins the
stacking state, which the model computes itself; `the_state_round_trips_through_json`;
`every_dependency_sits_in_an_earlier_layer`; `the_layout_is_deterministic` lays out the same board
twice, with tasks in a shuffled order, and gets the same positions.

Out of scope: drawing.

### taskui-agent-driver

- `Action`: an enum of what a user can do, starting with select, deselect, pan, zoom, and toggle
  a plan's lane. It parses from JSON, and the error names the known actions.
- `taskui shot --board <state.json> --out <file.png>` renders a state. Without `--board`, it
  renders the live board of the checkout.
- `taskui script <steps.json> --out <dir>` runs actions one by one on a headless window and
  writes, after each step, `NN.png`, `NN.state.json` and `NN.snapshot.txt`.
- `snapshot.rs`: the text snapshot, one line per visible element with its id, kind, text and
  bounds, for example `card rustfmt-nightly "claimed 5 h" at 56,124 472x116`.
- A golden image of a fixture board on Linux with software Vulkan, under
  `apps/taskui/tests/golden/`, compared with `GOLDEN_PIXEL_TOLERANCE` (the largest per-channel
  difference of a pixel that counts as equal) and `GOLDEN_MAX_DIFFERING_PIXELS`. A failure
  writes the expected, actual and difference images. macOS keeps no golden images.
- The golden test is the integration test `golden`, the one file `apps/taskui/tests/golden.rs`,
  which holds the comparison and the two constants. Cargo and Bazel's `cargo_package` both find
  it there; `cargo_package` refuses `tests/<dir>/main.rs` (`UNMODELLED`; ADR-20261204-1031,
  Enforcement, point 1). `apps/taskui/BUILD.bazel` lists each image in `cargo_package`'s `data`,
  so that the test finds it under Bazel. The viewer's golden tests have the same layout (plan
  `viewer`, `viewer-scaffold`).
- The golden images, the comparison and the two constants are test expectations, so a PR that
  rewrites an image or loosens the comparison waits for the code owner, as ADR-0033 point 7 asks
  for tests. `.github/CODEOWNERS` has a line for the directory and one for the file
  (ADR-20261222-0830), and `real_codeowners_protects_the_documented_paths`
  (`xtask/src/pull_request.rs`) checks a path under each, so that a lost line fails a test.
- `UPDATE_GOLDEN=1` rewrites the images locally; the PR says why the picture changed and
  shows both images.

Acceptance: `a_script_runs_its_actions_in_order`, `an_unknown_action_names_the_known_ones`,
`the_text_snapshot_names_every_visible_card`, `the_board_matches_its_golden_image`.

Out of scope: a live driver over a socket or MCP, unless scripts prove too slow.

### taskui-board

- The window: one lane per plan, cards coloured by state, and edges for dependencies, across
  lanes too.
- Pan by dragging, zoom with the wheel or a pinch around the cursor.
- Selecting a card highlights its whole chain, dependencies and dependants, and dims the rest.
  A side panel shows the title, the state and the claim, owner paths, acceptance tests, and the
  task's `plan.md` section.
- The style is calm and dense: dark and light themes, and one accent colour per state.

Acceptance: `selecting_a_card_focuses_its_chain`,
`the_details_show_the_plan_section_and_the_claim`, and `zoom_keeps_the_point_under_the_cursor`.
The first two run through `Action`s on the headless window and check the state and the snapshot.

Out of scope: editing tasks. The board only reads.

### taskui-live

- Refresh: every 30 seconds, and on a key, re-read the plans and the remote's `task/*` branches.
  A changed task shows as changed until it is selected.
- The now view, the default: claimed and ready tasks and the next layer after them, with
  finished tasks folded into one count per plan, such as `guardrails: 3 done`. One action shows
  everything.
- Search by ID or title: matches stay bright, the rest dims.
- The critical path: the longest chain of unfinished tasks, highlighted on demand.

Acceptance: `a_new_claim_appears_after_a_refresh` uses a local bare repository as the remote;
`finished_tasks_fold_into_a_count_per_plan`; `search_dims_the_cards_that_do_not_match`;
`the_critical_path_is_the_longest_unfinished_chain`.

Out of scope: pull requests, issues and history, each a later plan.

### lints-nightly-port

The maintainer's goal (a) on #309 (2026-12-03): one nightly for the lints and the apps, for
consistency across code and tooling, done "properly later, without weakening any lint (in
particular `nami_recursion` under the new trait solver), with its own PR for the changed
expected outputs". #309 stays open as this task's tracking issue, and records what
`nightly-2026-10-01` breaks.

`nightly-2026-08-20`, in `lints/rust-toolchain.toml`, cannot compile `gpui_macros`
(`str::trim_prefix` is unstable there). Move it to the newest nightly that `dylint_linting` and
`clippy_utils` support and that builds gpui at the pinned Zed revision: one that reports
`1.101.0-nightly` or later, so it holds everything stable 1.100 has. #288 found
`nightly-2026-10-01`, with `clippy_utils` at `a7fb0ed8a7b593daa6fb8c3d5e161cd9e0d06fb8` and
`dylint_linting` and `dylint_testing` kept at `=6.4.0`.

- Move `clippy_utils` to the revision that matches the nightly, and port the lints' source to
  that nightly's compiler API. #309 names three call sites on `nightly-2026-10-01`; the lints
  written since may add more.
- **Bazel moves with them** (#1294). `--config=dylint` takes its compiler from `MODULE.bazel`, not
  from `lints/rust-toolchain.toml`, and `clippy_utils` from `lints/Cargo.lock`, so moving one side
  alone breaks the gate's dylint step. In `MODULE.bazel` the port moves the nightly's version, the
  rustfmt version, the sha256 of its `rustc-dev` archives, the tests' rustup toolchains and
  `DYLINT_TOOLCHAIN`, and `MODULE.bazel.lock` follows. `lints/BUILD.bazel` names the lint library
  after the nightly. In `bazel/dylint/`, `out_dir/extra_symbols.rs` is generated again for it
  (`bazel/README.md`, Pins), the comment in `BUILD.bazel` names it, and `dylint.bzl` and
  `Cargo.lock` change only if the driver, or gpui under the aspect, needs it.
  `MODULE.bazel`, `MODULE.bazel.lock`, `bazel/dylint/Cargo.lock` and, in `lints/`, `Cargo.toml`,
  `Cargo.lock` and `rust-toolchain.toml` are protected, so they go in a commit of their own.
- **Six more files name the skip of the two apps,** besides `xtask/src/dylint.rs`, the two check
  scripts and `bazel/README.md` (below), and change with it. In `xtask/tests/workflows.rs`,
  `ci_gate_runs_check_full` pins the dylint line of `bazel/check-full.sh`, and in
  `xtask/tests/crate_graph.rs`, `dylint_lints_the_product_and_nothing_else` takes `taskui` and
  `viewer` out of the linted packages. In both only that exclusion goes, and the tests then require
  that both apps are linted: no other assertion is dropped or loosened. In `.bazelrc`, the comment
  on `--config=dylint` names the two apps as left out. In `lints/src/lib.rs`, the crate doc says
  that the gate's dylint step builds every member but the two apps, and that its lints never see
  `taskui`: both go. `AGENTS.md` and `.claude/agents/tigerstyle-reviewer.md` each state the skip in
  one sentence. The port drops only the exception of `taskui` and `viewer` from it, which fixes
  #1298. Both files are protected.
- **No lint is weakened.** Every report a lint makes on `main`'s UI cases is still made. #309
  lists the reports the new trait solver loses: `nami_recursion`'s in `recursion_growth`
  (`calls_nest`) and `recursion_drop_growth` (`start_climb`, `main`), and `unbounded_for`'s at
  lines 54, 57 and 60 (`-> impl ...`). The task decides how `nami_recursion` handles the new
  solver's overflow, and how `unbounded_for` sees through `impl Trait` again, so that each
  comes back. A lint's own query never makes the compiler emit a new error.
- **The changed expected outputs** are re-blessed only where the compiler's own output changes,
  whatever the lints do: #309 names `recursion_drop_glue_unnormalized` and
  `underscore_must_use`. They go in a commit of their own, and the PR says for each changed
  `.stderr` line whether it is the compiler's or a lint's. The port has a PR of its own, as the
  maintainer asked, with no other task's work in it; its fixes of the lints' firings in
  `apps/taskui` (below) go in a commit of their own. It is a ratchet `edit`, so it waits for the
  code owner.
- **Then the lints run on `taskui` again.** `cargo xtask dylint` no longer skips it, and the task
  fixes the lints' firings in `apps/taskui`. The scaffold's test, now named
  `the_lints_skip_only_the_tools_taskui_and_viewer`, gives way to `the_lints_run_on_the_apps`;
  strict-rust's `test-integrity` check reports the removed test as a note, which needs no
  `changes-tests` label since ADR-20261222-1326; the PR says why it goes. The removed test is the
  acceptance test of two done tasks, `taskui-scaffold` and `viewer-scaffold` (plan `viewer`), so in
  the same commit the port points both tasks' `acceptance` at `the_lints_run_on_the_apps`, leaving
  their `passes` as they are; it owns `docs/exec-plans/active/viewer/tasks.json` for that. The
  scaffold's ADR says its amendment ends here, so the port leaves it as it is.
- The nightly's rustfmt (ADR-0033, point 6) changes no file.
- **The viewer.** `viewer-scaffold` (plan `viewer`, ADR-20261217-0002, point 4) adds `viewer`
  to the skip list in `xtask/src/dylint.rs`, which this task also owns, so this task waits for
  it. When the port runs, it ends that skip too and fixes the lints' firings in `apps/viewer`
  (`cargo xtask dylint` already covers `viewer-core`, and `viewer-scaffold` narrows the Bazel
  scripts' `-//apps/...` so that they cover it too). The port also ends `bazel/check.sh`'s and
  `bazel/check-full.sh`'s exclusion of the two apps, and updates `bazel/README.md`'s dylint
  line and section to match. It owns those files, `apps/viewer/src` and `apps/viewer/tests`,
  and waits for `space-time-view`, the last viewer task that owns them, so tidy's
  `task-owner-paths` checks the order. A later viewer plan that owns those paths orders
  itself against the port. This puts the end of taskui's skip (#309) behind all of V1, a longer
  gap in a guardrail. Ending taskui's skip first and the viewer's later would keep `viewer`
  skipped after the port, which ADR-20261217-0002, point 4, and its Consequences rule out (both
  skips end together), so that needs a policy ADR and the maintainer's decision.
- If the lints cannot keep a report on any nightly that builds gpui, release the task and say
  why on #309: dropping a report needs the maintainer's decision there. Until then dylint keeps
  skipping `taskui`, as the scaffold's ADR says.

Acceptance: `nami_lints::ui_cases` passes with the cases as above. `the_nightly_has_str_trim_prefix`
calls `str::trim_prefix`, which `gpui_macros` uses, so it compiles only on a nightly where that is
stable, and fails on `nightly-2026-08-20`. `the_lints_run_on_the_apps` builds the arguments `cargo
xtask dylint` passes for a workspace with `taskui`, `viewer` and a third member under `apps/`, and
fails unless all three are linted, so a port that ends only taskui's skip fails it. `just dylint`
and the Bazel dylint step of `bazel/check.sh` and `bazel/check-full.sh` are clean on the whole
workspace, `apps/taskui` and `apps/viewer` included, `cargo test --locked` in `lints/` passes, and
`just fmt-check` changes no file, in the PR's `just check-full`.

Out of scope: any change to what a lint reports beyond keeping its reports under the new solver.
