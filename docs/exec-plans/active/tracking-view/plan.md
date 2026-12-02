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
as possible), so the scaffold joins the strict-rust line: it waits for
`lints-signatures-division`, which shares the root `Cargo.toml` with it, and strict-rust's
`naming-rules` waits for it. Through `naming-rules`, every later task of strict-rust, M0 (through
`rustdoc-gate` and `miri`), the guardrails tasks `usize-alias`, `recursion-cross-crate` and
`glossary` (through `review-tag-ratchet`) and the guardrails tasks after them, `determinism-hash`
included, now wait for the scaffold, and so for the code owner's approval of it. If the scaffold
is released because no nightly builds gpui, they stay blocked until a plan change takes it out of
the line again. The scaffold changes `ci.yml` before strict-rust's `test-integrity` creates the
workflow test `xtask/tests/workflows.rs`: a short gap, stated for the maintainer's review of the
scaffold. The tasks after the scaffold own only `apps/taskui/src` and `apps/taskui/tests`, which
nothing else owns, so they run beside the strict-rust line and M0. A strict-rust task that fixes
its rule's firings in `apps/taskui` may edit the same files as a taskui task at the same time;
that shows up as a merge conflict, not as a broken check.

**Who approves.** `taskui-scaffold` waits for the code owner: it changes manifests, `deny.toml`,
`lints/` and CI. The source under `apps/taskui/` has no code owner, so the later tasks merge on the
AI review, as long as they leave `apps/taskui/Cargo.toml` and the golden directory
`apps/taskui/tests/golden/` alone. The scaffold therefore adds every dependency the plan needs.

| # | Task | What it adds | Approval |
|---|---|---|---|
| 1 | `taskui-scaffold` | the app, the `deny.toml` split, a dylint nightly that builds gpui, CI on Linux and macOS | owner |
| 2 | `taskui-model` | the board model, its JSON state, the layout | AI review |
| 3 | `taskui-agent-driver` | `taskui shot`, `taskui script`, the text snapshot, a golden image | owner (its golden image) |
| 4 | `taskui-board` | the interactive board | AI review |
| 5 | `taskui-live` | live refresh, the now view, search, the critical path | AI review |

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
  like its firings anywhere else.

### taskui-scaffold

Three parts, each in commits of its own.

#### The dylint nightly

`nightly-2026-08-20`, in `lints/rust-toolchain.toml`, cannot compile `gpui_macros`
(`str::trim_prefix` is unstable there). Move it to the newest nightly that `dylint_linting` and
`clippy_utils` support and that builds gpui at the pinned Zed revision: one that reports
`1.101.0-nightly` or later, so it holds everything stable 1.100 has.

- Move `clippy_utils` to the revision that matches the nightly, and `dylint_linting` and
  `dylint_testing` if needed.
- The task owns only the lints' toolchain file and manifests, not their source, UI cases or the
  rest of the tree. Pick a nightly with which the lints build and their UI cases pass unchanged,
  and whose rustfmt (ADR-0033, point 6) changes no file. If no nightly that builds gpui does
  that, release the task and file an issue that names the nightly and what it breaks: moving the
  lints' source or reformatting the tree is a task of its own.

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

#### CI

- The `ci` workflow builds and tests on Linux as now; the app comes with the workspace. Its
  Vulkan is Mesa's software driver, installed by the job if the runner lacks it.
- `.github/workflows/taskui.yml` holds a `taskui (macos)` job on `macos-latest`. It runs `cargo
  nextest run --locked --no-tests=fail -p taskui`, where the tests that render are compiled only off
  macOS: on macOS, headless rendering panics off the main thread, and every test runs on a worker
  thread (zed#67713). Then it builds the app and runs the binary, which renders on the main thread
  (zed#67713), and checks that the PNG exists and is not one colour. The maintainer's MacBook
  rendered the spike's board this way, labels included.

Acceptance: `a_shot_draws_every_label` renders a board, then the same board with empty labels,
and fails unless the two images differ inside every card's label area, which catches the missing
glyphs. `a_shot_has_the_window_size` checks the image size against the window size and scale.
Both render, so they are compiled only off macOS. `the_fixed_board_has_three_lanes` renders
nothing and runs on macOS too, so the macOS job always runs a test.

Out of scope: the real task data (`taskui-model`) and any interaction.

### taskui-model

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
claim branches and compares it with states written out by hand: ready, claimed with its holder and
session, blocked on named tasks, and can stack on a named branch. It also pins the stacking state,
which the model computes itself; `the_state_round_trips_through_json`;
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
  difference of a pixel that counts as equal) and `GOLDEN_MAX_DIFFERING_PIXELS`, both in
  `apps/taskui/tests/golden/tolerance.rs`. A failure writes the expected, actual and difference
  images. macOS keeps no golden images.
- The golden test is the integration test `golden`, `apps/taskui/tests/golden/main.rs`, which
  Cargo finds without a manifest entry, with its comparison and the two constants beside it.
- The golden images, the comparison and the two constants are test expectations.
  `apps/taskui/tests/golden/` has a code owner (CODEOWNERS, from `taskui-scaffold`), so a PR that
  rewrites an image or loosens the comparison waits for the owner, as ADR-0033 point 7 asks for
  tests. `UPDATE_GOLDEN=1` rewrites the images locally; the PR says why the picture changed and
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
