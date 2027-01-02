# Guardrails: build the mechanisms that the documents promise

## Goal

The ADRs and `docs/TIGER_STYLE.md` name checks that nobody has built. Until one exists, the style
guide tags its rule `[planned:<id>]` instead of claiming enforcement, and the rule is held by
review only. This plan is the backlog of those mechanisms: one task per row of `PLANNED` in
`xtask/src/tidy/registry.rs`, with the same id. `cargo xtask rules` lists them with their references.

Gaps that nobody has promised a check for are not here. They are GitHub issues of kind
`guardrail-gap` (ADR-0021), which `cargo xtask task ready` lists next to these tasks. An issue
that needs more than one small PR becomes a task of this plan when the planner picks it up.

## How the backlog stays honest

- Review: a tag in the style guide names something that exists, so that a planned mechanism is not
  passed off as built. A test, `xtask/tests/clippy_fixtures.rs`, holds only the `[clippy:..]` and
  `[rustc:..]` tags, to the lint table (ADR-20261223-0701).
- Review: every row of `PLANNED` has a task here, so that a promise is not dropped silently. No
  check compares the two (ADR-20261223-0701).
- Tidy rule `rules-doc`: no copy of the rules document is committed; `cargo xtask rules` prints
  it from the registry, so it cannot drift (ADR-20261201-1517).

## Finishing a task

A mechanism is built when its acceptance tests pass on `main`. The same PR then:

1. deletes the row from `PLANNED` and, for a tidy rule, adds the row to `RULES` (or to a ban
   table) with its two fixtures in `xtask/fixtures/tidy/`;
2. retags the style guide from `[planned:<id>]` to the real mechanism;
3. checks its row in what `cargo xtask rules` prints (nothing is committed for it);
4. sets its own task's `passes` once `cargo xtask task test <id>` passes, and no other
   (ADR-20261129-1827).

`docs/playbooks/add-a-guardrail.md` has the steps in full.

## Order

The tasks form one chain: each depends on the one before it, and the `strict-rust` plan's
shared line sits between `doc-example-sync` and `usize-alias`. Since 2026-12-07 two tasks of
the chain sit inside that line instead, before `rustdoc-gate`: M0's `m0-style-guide` ──
`determinism-hash` ── `alloc-after-init` ── `rustdoc-gate` (strict-rust), and the chain ends
`glossary` ── `tier-tag` ── `ghost-nan-fill` (the M4 plan) ── `test-tolerance` ──
`floor-activation-count`.

- **Why a chain.** Steps 1 to 3 above edit `xtask/src/tidy/registry.rs`, `docs/TIGER_STYLE.md`
  and `docs/RULES.md` in every task. Two unfinished tasks may not own the same path (ADR-0011),
  so the tasks cannot run side by side.
- **Why this order.** The tidy rules and lints need no code that did not exist yet.
  `determinism-hash` needs M0's commands and `alloc-after-init` M0's time loop; both have
  merged, so they go as early as the shared files allow. `usize-alias` waits for `review-tag-ratchet`, the end of
  `strict-rust`'s shared line, only because both edit `registry.rs` and `RULES.md`. `tier-tag` needs the
  reference crate, which has merged too.
- **The `strict-rust` plan runs inside this chain,** between `doc-example-sync` and
  `usize-alias`, for the same reason: its tasks edit the same files. Its lints are cheap only
  while `crates/` is small, so they go first; its plan says why. A few of its tasks run beside
  the chain. Its CI task `rustdoc-gate` waits for `alloc-after-init`, and so for
  `determinism-hash`: the hash and the gate both edit `.github/workflows/ci.yml` and
  `xtask/tests/workflows.rs`, and `alloc-after-init` owns `crates/solver/Cargo.toml`, inside the
  gate's `crates`. Since 2026-12-05 M0 no longer waits for `rustdoc-gate`; instead
  `rustdoc-gate` waits for M0's code tasks (the strict-rust and m0-advection plans say why).
  Its `determinism-matrix` waits for `determinism-hash`, and since 2026-12-17 `rustdoc-gate`
  waits for it, for `workflows.rs`, instead of it for the gate (the strict-rust plan says why).
- **Reordered on 2026-12-07.** `m0-style-guide`, `determinism-hash` and `alloc-after-init`
  stood at the end of the chain, after `tier-tag`, for shared files only: no task there needs
  another's mechanism. Hashing the output needs only `m0-cli`, not the allocation test, and
  `m0-style-guide` needs only `m0-update`. Their old place came from before 2026-12-05, when M0
  waited for this chain; since then the rule is that M0 goes first where plans share a path.
  The reason the hermetic-bazel plan gave for putting `taskui-task-model` before `rustdoc-gate`
  (the gate waits for M0's code anyway) went stale when `m0-restart` and `m0-wire-references`
  merged, so these three now fill that wait instead of trailing eight tasks behind it.
  `floor-activation-count`, which waits for a later scheme anyway, moved from after
  `m0-style-guide` to after `tier-tag`, so it stays at the end of the chain.
- **One tracking-view task runs inside that line,** `taskui-scaffold`, right after
  `lints-signatures-division`. On 2026-12-02 the maintainer put `lints-nightly-port` and then
  the scaffold there (#288), with a fallback: if either stalls, it is taken out again. The port
  stalled on 2026-12-02 (#309), so both left it. On 2026-12-03 the maintainer decided on #309
  that the lints stay on their nightly and `just dylint` skips `apps/` (the scaffold skips its
  one app, `taskui`, by name, under a policy ADR), so the scaffold went back
  in without the port: `usize-alias` and every task after it wait for the scaffold, and this
  chain slips by that one task. The port stays out of the line and nothing here waits for it.
- **To relax it,** the planner can take the three shared files out of `owner_paths` and accept
  a small rebase on them. That is a decision for the maintainer.

| # | Task | Mechanism | Needs |
|---|---|---|---|
| 1 | `float-eq-in-eq-fn` | tidy rule | nothing |
| 2 | `clippy-fixtures` | test | nothing |
| 3 | `doc-example-sync` | test | nothing |
| 4 | `determinism-hash` | CI job | M0's commands; `m0-style-guide` (order only) |
| 5 | `alloc-after-init` | test | M0's time loop; `determinism-hash` (order only) |
| 6 | `usize-alias` | dylint lint | `review-tag-ratchet` of `strict-rust` (order only) |
| 7 | `recursion-cross-crate` | dylint lint | nothing |
| 8 | `glossary` | document and tidy rule | nothing |
| 9 | `tier-tag` | tidy rule | M0's reference tasks |
| 10 | `test-tolerance` | tidy rule | M4's last task, `m4-example` (order only) |
| 11 | `floor-activation-count` | test | a scheme with a floor or positivity limiter (none planned yet) |

`thresholds-file` and `reference-suite` moved to the plan `m0-advection`, narrowed to code in
`crates/reference/`, so that M0's references do not wait for this chain. The tags they promise are
retagged by `tier-tag`. `m0-style-guide` (in `m0-advection`) edits the style guide, so it joins
the chain; since 2026-12-07 it comes first, before `determinism-hash`.

Every task under `crates/reference/`, `.github/` or `docs/TIGER_STYLE.md` touches protected paths,
so its PR waits for the code owner (ADR-0008, ADR-0015); most of `xtask/` and `lints/` has no owner
(ADR-20261222-1353). A reference is
written by a different session from the one that implements the feature it tests (ADR-0007).

## Tasks

The section of a finished task says what its pull request built. ADR-20261223-0701 has since removed
the rule of `float-eq-in-eq-fn` and the test of `doc-example-sync`.

### float-eq-in-eq-fn

Clippy's `float_cmp` skips functions whose name contains `eq` (ADR-0006, Known gaps). Add a tidy
rule that reports `==` and `!=` between float expressions in such functions, in nami crates
outside tests. Tidy has no types, so the rule needs a syntactic stand-in for "float". Start
narrow: a float literal on either side, or operands that are parameters declared `f64`. Say in
the rule's summary what it does not see.

Out of scope: comparisons outside `eq`-named functions, which clippy already covers.

### clippy-fixtures

`clippy.toml` bans paths by name, and the workspace lint table switches lints on by name. A
toolchain bump can rename a lint or stop a path from resolving, and the ban then goes silent.
Add one planted violation per `disallowed-methods` and `disallowed-types` entry and per lint
that a `[clippy:..]` or `[rustc:..]` tag in the style guide names, under `xtask/fixtures/clippy/`,
and a test that runs clippy on them and expects each to fire.

Out of scope: lints of the pedantic group that no tag names.

### doc-example-sync

The code blocks in `docs/TIGER_STYLE.md` are not compiled, so an example can break a rule that
the text around it states. Extract every `rust` block and run it through the same gate as the
code: it compiles, clippy is clean and the tidy source rules pass. A block that is also real
code (`update_pencil`) must equal its source in `crates/kernels/`.

Out of scope: blocks marked as fragments, which need a marker that the task defines.

### usize-alias

Tidy's `usize` rule reads syntax, so `type Idx = usize;` in another crate, or a local variable
whose type is inferred, gets around it (ADR-0002). Add a dylint lint that reports a value of
type `usize` in a public signature or a field of a nami crate outside `base::index`, after
aliases are resolved. Decide in the task whether locals are in scope, and say so in the lint's
documentation: slice lengths are `usize`, and they must stay usable.

### recursion-cross-crate

`nami_recursion` checks each crate on its own. A generic function in `kernels` that calls a
trait method, with an impl in `solver` that calls the function back, is a cycle that neither
check sees: the bodies of upstream functions are not available under `cargo check`. Find a
sound approximation, for example: a call to a non-local generic function whose type arguments
name a local type may call any local impl of the traits in its bounds. dylint does not run on the
tools (ADR-20261223-0701), so `xtask`'s `syn` visitors need no exemption.

### glossary

`TIGER_STYLE.md` says that each word has one meaning, recorded in `docs/glossary.md`. The file
does not exist. Write it from the terms the ADRs and the code already use ("flux" and
`flux_physical`, "pencil", "ghost layer", "reference", "tier"), and add a tidy rule that checks
its form: one entry per term, sorted, no term defined twice.

Out of scope: checking that the code uses each word in its one meaning. That stays with review.

### tier-tag

Also retag the style guide's `[planned:thresholds-file]` and `[planned:reference-suite]` tags to
the mechanisms that `m0-advection` built, and change the rule on magic tolerances from
`reference/thresholds.toml` to `crates/reference/src/thresholds.rs` (ADR-0042).

Every reference test names its tier (ADR-0007). Add a tidy rule that requires the tier in the
goal comment of each test under a `tests/` directory of `crates/reference`, and fix the tests
that exist by then. The rule also reads `crates/solver/tests/*_reference.rs` (#1305).

### test-tolerance

ADR-0042 promises a rule that rejects a float literal used as a tolerance in a test outside
`crates/reference/src/thresholds.rs`. `magic-tolerance` does not cover it: it skips test code. Add the
tidy rule `test-tolerance`, for the tests of `crates/` at least, and say in its row whether it reads
`apps/` too.

- **What counts as a tolerance.** What `magic-tolerance` counts: a float literal in (0, 1e-6]. Here it
  counts where a comparison by `<`, `<=`, `>` or `>=` in test code uses it, directly or through a
  constant of the same file. So a sign check such as `speed > 0.0`, a range check such as
  `shift.abs() <= 1.0`, and a small input or expected value, such as an end time of 1.0e-200, are not
  tolerances. The rule's row says what it does not see, such as a tolerance above 1e-6 or a multiple
  of `f64::EPSILON`. Review holds those.
- **What it finds today.** Among others, `MASS_TOLERANCE` in `crates/solver/tests/commands.rs`,
  `ROUND_OFF_THRESHOLD` in `crates/solver/tests/integrator_order.rs`, and literals in the unit tests of
  `crates/solver/src/euler.rs`, `crates/solver/src/shallow.rs` and `crates/kernels/src/euler/hllc.rs`.
  List them all first. Move each to `thresholds.rs` with the same value and a doc comment that derives
  it. `kernels` does not depend on `reference`, so for its tests the task says where the tolerance
  goes, such as to a test of `solver`. Never narrow the rule to let one pass.
- **Its place in the chain.** M4's tasks own `crates/solver`, so it waits for the last of them,
  `m4-example`. It comes before `floor-activation-count`, with which it shares `registry.rs` and the
  style guide, because that task waits for a scheme that nobody has planned.
- **Approvals.** The code owner's, for `thresholds.rs` and the style guide, and probably the label
  `changes-tests`, for the tests it edits.

Out of scope: a tolerance computed at run time.

### floor-activation-count

Not before the first scheme with a floor or a positivity limiter, such as first-order flux
correction (ADR-0036). M0 and M0b have none, and M2 plans none (the M2 plan, open question 3). It
waits at the end of the chain until then.

A floor or limiter that is part of a scheme counts each activation and reports the count per
step (`TIGER_STYLE.md`, Physical admissibility). Add the counter to the first scheme that has
one, and a reference test that fails on an unexpected count. This is what turns "no silent
floors" from a review rule into a check.

### alloc-after-init

`crates/alloc-guard` can prove that code does not allocate, and nothing uses it yet. Add a test
in `crates/solver` that installs the counting allocator, runs `Solver::init`, and wraps a number
of time steps in `assert_no_allocations` (ADR-0003).

### determinism-hash

ADR-0005 promises bitwise identical output across platforms. Add a command that runs a
canonical problem set and hashes the raw output bits, a blocking CI step that runs it twice
with the same seed and compares, and a post-merge step that compares Linux x86_64 with macOS
arm64. A changed hash labels the PR `changes-results` (ADR-0008).
