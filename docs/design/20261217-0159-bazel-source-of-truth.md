# ADR-20261217-0159: Bazel is the source of truth for building, testing and linting

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261204-1031 (point 1, "cargo stays the source of truth"; point 6.1, "Cargo
  remains complete on its own"; Consequences, "Two build definitions until cargo's own checks
  retire"); ADR-20261204-1907 (Summary, "every run while the variable is unset, takes the
  `just` jobs as before" and "deleting the variable is the fallback"; point 1, "and with the
  variable unset every run does"; point 4, "It switches every run back to the cargo path" and
  "The cargo path stays in `ci.yml` while the switch exists"; Consequences, "Either way the
  fallback of point 4 restores the cargo path in one step": after step 4.2 the cargo path is
  gone, and deleting the variable sends the Bazel jobs to `ubuntu-latest`); ADR-20261205-0356
  (Summary, "deleting the variable is the one fallback for every event"; point 1, "While it
  is unset, a merge group runs the cargo path on GitHub's runners"; point 3, "The fallback is
  deleting the variable" and "takes the cargo path"; point 6, "While the variable is unset, a
  push runs the cargo path on GitHub's runners"; Consequences, "Unset, everything returns to
  cargo": the same, after step 4.2);
  ADR-20261204-1959 (point 2, "keep one plain switch or fallback to go back") and
  ADR-20261205-0442 (point 1, "Switch over, and keep one switch back"): a switch back lasts
  while the old path exists, and the change that removes the old path ends it (point 5 here),
  so that ADR-20261205-0442's point 2 exception, cargo checking `main` during a fallback, has
  no case left after step 4.2; ADR-20261205-1214 (Summary, "every check runs on Bazel and
  none on cargo, except the nightly's cargo-gamma", and point 1, "While it is set, no check
  runs on cargo": Miri and the tools of point 3 here stay on cargo too; point 1, "Deleting it
  returns every job to cargo. Each job's cargo form stays in the workflows only as that way
  back": as for ADR-20261204-1907; point 2, "xtask's commands", and point 11.2, "and xtask's
  commands in the jobs of point 8", for the jobs that run only a tool of point 3 here, while
  `ratchet-review.yml`'s judge still moves to Bazel; point 2, the lints' UI tests, "a new
  `just` recipe joins `check-full`": it is one of the last recipes added, as point 4.1 here
  wires it, and goes in step 4.3, after `lints (UI tests)`'s cargo form goes in step 4.2;
  Consequences, "While the switch is set, cargo checks nothing but the mutants. Cargo stays
  the source of truth for what is built (ADR-20261204-1031, point 1) and the path back", and
  "The jobs that stay on GitHub's Linux runners build xtask with Bazel from nothing", for the
  same jobs as point 2); ADR-20261205-1211 (point 3: a checkout with no
  Bazel build runs `just check dylint` only until the `just` path goes)
- Summary: Bazel builds, tests and lints nami, locally and in CI. The `just` and cargo check
  path is retired: no new check gets a cargo form, and each cargo form goes once its check runs
  on Bazel. Cargo stays only for the manifests and the lockfile that Bazel reads, cargo-gamma,
  Miri, nami's own tools that check no code, the Claude Code hooks' driver, rust-analyzer and
  editors, and macOS where Bazel is not there yet. The switch back to cargo ends when CI's
  cargo forms go.
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement of points 2 and 4, the
  `justfile`, `bazel/` and most of `xtask/` have no code owner (ADR-20261222-1353)
- Changed: 2026-12-31, #1344, ruled by the maintainer: point 3, no CI job runs on
  macOS (ADR-20261231-1643)

## Context

ADR-20261204-1031 brought in Bazel beside cargo, with cargo as the source of truth, and planned
CI's move in three phases. Since then the gate of every pull request from `namicfd/nami` and of
every merge group runs `bazel/check-full.sh` at home (ADR-20261204-1907, ADR-20261205-0356),
the macOS jobs run Bazel (ADR-20261205-1214), and the stop hook runs only `bazel/check.sh`
where the checkout has a Bazel build (ADR-20261205-1211). Each CI job keeps its cargo form as
the way back when `NAMI_BAZEL_RUNNER` is deleted, and the `justfile` keeps every recipe.

So the gate's checks are written twice, as `just` recipes and as Bazel targets, and a test
pins that every recipe of `just check-full` runs on the cargo path and has a named part of
`bazel/check-full.sh` (`xtask/tests/ci_gate_recipes.rs`). AGENTS.md's commands lead with
Bazel since #951, but still name `just`: the gate's recipes that `bazel/README.md` maps,
`just fmt` and the stop hook's `just` path. And some checks have only a cargo form, although
ADR-20261205-1214, point 1, says that none runs on cargo while the switch is set.

The maintainer ruled on 2026-12-17, relayed by their supervisor session, that Bazel is the
single build path. Points 1 and 2 write that ruling down. Points 3 to 5 propose what stays on
cargo, the order of the removals and the way back. The maintainer decides them on this ADR's
pull request.

**What runs on cargo**, on `main` at ba349ba with `NAMI_BAZEL_RUNNER` set:

| What | Where | Bazel form |
|---|---|---|
| `just check`, `just check-full` and their recipes | the stop hook in a checkout without `MODULE.bazel` | `bazel/check.sh`, `bazel/check-full.sh` |
| `gate (checks)`, `gate (tests)`, `gate (release-checked tests)` | `ci.yml`: a fork's pull request, and every run while the switch is unset | `gate (bazel)`; forks' form planned (ADR-20261205-1214, point 2) |
| the cargo steps of `gate (macOS arm64)` and `taskui (macos)` | while the switch is unset | their Bazel steps |
| the determinism hash, `cargo xtask determinism` | `gate (tests)`, `gate (bazel)`, `gate (macOS arm64)` | none (#945) |
| `bare metal` | `ci.yml`, every run | none (#944) |
| `lints (UI tests)` | `ci.yml`, every run | none; planned (ADR-20261205-1214, point 2) |
| `test integrity` | `ci.yml`, pull requests and merge groups | `bazel run //:test_integrity` (#951); the job still runs cargo |
| check-pr, and `cargo xtask task test` | `gate (tests)`, `gate (bazel)`; agents | none; planned (ADR-20261205-1214, point 2) |
| `base gate`, `ratchet (head)`, `ratchet`, `ratchet (canonical diffs)`, `ratchet-review.yml`'s judge | `guardrails.yml`, `post-merge.yml`, `ratchet-review.yml` | locally, `bazel run //:ratchet` supplies the xtask binaries; the rest planned (ADR-20261205-1214, point 2) |
| `miri` | `post-merge.yml` | none |
| `mutants (full)`, cargo-gamma | `post-merge.yml`, nightly | none |
| `pr body`, `adr clashes`, `file queue failure`, `review (select)`, `review (model)`, `review (post)` | `pr-body.yml`, `queue.yml`, `review.yml` | none; ADR-20261205-1214, point 2, plans xtask from Bazel |
| the Claude Code hooks, `cargo xtask hook` | `.claude/settings.json` | the stop gate runs `bazel/check.sh` |
| the other `cargo xtask` tools, and `agent-token` | agents | none |

## Decision

1. **Bazel is the source of truth for building, testing and linting nami,** locally and in CI.
   Every check of nami's code is a Bazel target, run through `bazel/bazel.sh`: `bazel/check.sh`
   is the stop gate and `bazel/check-full.sh` the full gate. `Cargo.toml` and `Cargo.lock`
   stay the declaration that Bazel reads. They decide the packages, dependencies, features and
   editions, and crate_universe and `bazel/cargo_package.bzl` derive Bazel's targets from them
   (ADR-20261204-1031, point 1). Reading them is not a second build path. The rest of that
   point holds: every Bazel config matches a cargo profile, flag for flag, because the tools of
   point 3 still build with cargo.
2. **The `just` and cargo check path is retired.** No new check gets a cargo form. A new check
   is a Bazel target, and a new CI job that checks code runs Bazel. The `justfile` gains no
   recipe beyond the last ones that step 4.1 wires to a part of `bazel/check-full.sh`, and
   those go in step 4.3 with the rest.
   Each cargo form that exists goes once its check has a Bazel form on `main`, in the order of
   point 4. That covers the cargo forms of CI's jobs, the `justfile`'s check recipes and the
   stop hook's `just check dylint` for a checkout without `MODULE.bazel` (ADR-20261205-1211,
   point 3). Until then each stays as it is. This ADR's pull request removes nothing.
3. **What stays on cargo, and why:**
   - **The manifests and the lockfile.** Bazel reads them (point 1). A dependency changes in
     `Cargo.toml` or through `cargo update`, and the next build updates `MODULE.bazel.lock`
     (`bazel/README.md`, Pins). crate_universe and the deny repository rule run cargo
     themselves, to resolve the lockfile and read the workspace's metadata.
   - **cargo-gamma, the nightly mutants** (ADR-20261204-1926). It edits the source and builds
     and tests each mutant with cargo. No Bazel driver for it exists, and writing one would
     mean a mutation tool of nami's own (ADR-20261205-1214, point 2).
   - **Miri, the `miri` job after merge.** `cargo miri test` runs the tests of `base`,
     `kernels` and `alloc-guard` in Miri's interpreter, on the nightly. nami's Bazel build has
     no Miri runner, and rules_rust ships none. Like the mutants, it checks what no other job
     checks, so it runs beside nothing.
   - **nami's own tools that check no code,** locally and in CI. These are the `cargo xtask`
     commands that agents run as part of their work: `task` (except `check-pr` and `test`),
     `issue`, `adr`, `protected`, `pr-body`, `queue`, `review`, `rules`, `doctor` and `fmt`,
     which writes the format. `agent-token` is one too, and so are CI's jobs that run only such
     a tool: `pr body`, `adr clashes`, `file queue failure`, `review (select)`,
     `review (model)` and `review (post)`. They read the plans, a diff or GitHub, and write a
     file, a comment or an issue. None of them builds, tests or lints nami's code. `cargo
     xtask` builds xtask alone, incrementally, while a Bazel run would start a Bazel server in
     every checkout, for tools that an agent runs many times in a session. This amends
     ADR-20261205-1214, point 2, which planned xtask from Bazel in those jobs.
     `ratchet-review.yml`'s judge runs the ratchet, which checks code, so it moves to Bazel
     with the ratchet. The commands that check code (`tidy`, `test`, `deny`, `dylint`,
     `fmt --check`, `ratchet`, `test-integrity`, `determinism`, `task check-pr` and
     `task test`) run through Bazel, each once it has a Bazel form (point 4). `tidy`, `test`,
     `deny`, `dylint` and `fmt --check` have theirs already.
   - **The Claude Code hooks' driver,** `cargo xtask hook` (ADR-0019). It runs the session
     start, the check before each Bash command, the post-edit feedback and the stop hook, whose
     gate is Bazel's (`bazel/check.sh`, ADR-20261205-1211). On every edit, the post-edit hook
     formats an edited Rust file and runs the tidy rules that need only that file. It gives
     feedback and decides nothing: the stop gate decides.
   - **rust-analyzer and editors.** They read cargo's workspace and run `cargo check`, and
     they decide nothing. rules_rust's generated `rust-project.json` would be one more
     generated file to keep current.
   - **macOS where Bazel is not there yet.** The stop hook holds only linux-amd64's bazelisk
     pin, so on a Mac its gate fails (ADR-20261205-1211, Consequences). On a Mac, such as the
     one that runs taskui (ADR-20261201-2115, Evidence), building by hand may use cargo until
     the hook pins darwin-arm64. No CI job runs on macOS (ADR-20261231-1643).
   - **Forks are not an exception.** ADR-20261205-1214, point 2, moves a fork's gate to
     `gate (bazel)` on `ubuntu-latest`, without a cache (point 3 there). Until that is built,
     a fork's pull request runs the cargo gate.
4. **The removals, in order,** each step in pull requests of its own, filed as issues:
   1. **The missing Bazel forms.** Three are forms that ADR-20261205-1214 does not name: the
      determinism hash (#945), the bare-metal build (#944) and test integrity, whose form
      #951 added (`bazel run //:test_integrity`) and whose CI job still runs cargo. The rest
      are the forms of ADR-20261205-1214, point 11.2, tracked by #402: the lints' UI tests,
      check-pr with `cargo xtask task test`, the ratchet with `base gate` and the canonical
      diffs, and forks' `gate (bazel)`. Each switches over behind `NAMI_BAZEL_RUNNER`
      (ADR-20261205-1214, point 1).

      Until step 2, each form is wired within the rule of
      `bazel_check_full_covers_every_check_full_recipe` (`xtask/tests/ci_gate_recipes.rs`),
      which stays as it is. That test pairs each recipe of `just check-full` with a part of
      `bazel/check-full.sh` in its table `BAZEL_PARTS`, and the script must run each part
      once. There are three ways a form is wired:
      - **A Bazel target under `//...`,** as #945 plans for the determinism hash, runs in the
        `check` part, which exists. It needs no recipe and no change to the test.
      - **A step of its own job,** such as check-pr in `gate (bazel)`, the ratchet jobs,
        `base gate`, and test integrity's job running #951's `//:test_integrity`, is no part
        of `check-full`. It needs no recipe or change to the test either.
      - **A form that needs a part of its own** gets a recipe in `check-full`, a row of
        `BAZEL_PARTS` that pairs it with that part, and the part's `run` line in
        `bazel/check-full.sh`, and a cargo-path job runs the recipe, as `ci_gate_recipes`
        asks. That is ADR-20261205-1214, point 2's plan for the lints' UI tests: their new
        recipe, run by `lints (UI tests)` on the cargo path. The bare-metal build does the
        same with the existing `bare-metal` recipe if it cannot be a target under `//...`
        (#944).

      Those recipes are the last added. Until step 2, each job's cargo form stays behind the
      switch, pinned by `ci_gate_recipes.rs` and `xtask/tests/workflow_runners.rs` as today.
   2. **CI's cargo forms go** (#946), once every form of step 1 is on `main`. That removes the
      three cargo gate jobs and `gate`'s choice between two paths, the cargo steps of the other
      jobs, the setup action's tools that only those install, and the parts of the tests that
      pin them. It also ends the switch back to cargo (point 5), and updates the texts that
      state the switch-back rule (Enforcement).
   3. **The local cargo path goes** (#947), after step 2, because CI's cargo jobs are what
      still run the recipes. That removes the `justfile`, `cargo xtask way-out`, the stop
      hook's `just` path and `just`'s pin, and the docs stop naming `just`. #951 has already
      made AGENTS.md's Commands section Bazel-first; its remaining `just` mentions go with
      this step.

   No step waits through a trial period once its forms are in (ADR-20261204-1959, point 2).
5. **The switch back ends with the cargo path.** ADR-20261204-1959, point 2, and
   ADR-20261205-0442, point 1, keep one switch back for a migration. ADR-20261204-1907, point
   4, made it the deletion of `NAMI_BAZEL_RUNNER`, which today moves Linux CI back to cargo,
   and left the cargo path's removal to a later step. This point amends both general rules:
   a switch back lasts while the old path exists, and the change that removes the old path
   ends it. That change needs the maintainer's approval, as step 4.2 does through
   `.github/CODEOWNERS`.

   So from step 4.2 on, **a fault in Bazel itself has no switch back.** A broken rule set,
   toolchain or download blocks every pull request until it is fixed, or until the change that
   brought it is reverted. This is a loosening, and the maintainer decides it on this ADR's
   pull request. It is why the cargo path can go at all: a switch back kept for good is the
   old path kept for good, with every check written twice, which point 2 retires. Before Bazel,
   a fault in cargo, rustup or a toolchain pin had no switch back either: it was fixed or
   reverted.

   No new toggle replaces the switch (ADR-20261204-1959, point 2). After step 4.2,
   `NAMI_BAZEL_RUNNER` keeps one job, naming the home runner for the Bazel jobs. If it is
   deleted, they run on `ubuntu-latest` without the host's cache. That is slower, not wrong
   (ADR-20261204-1959, point 3), and it is the same Bazel path on another machine, which is not
   side by side (ADR-20261205-1214, point 4). It moves the jobs off a broken host, and is no
   way back from a fault in Bazel.

## Enforcement

- Point 1: the stop hook runs only `bazel/check.sh` where the checkout has `MODULE.bazel`
  (`GateRun::choose` in `xtask/src/hook.rs`, ADR-20261205-1211). In CI, `gate (bazel)` runs
  the gate while the switch is set, and `xtask/tests/ci_gate_recipes.rs` pins that it runs
  `bazel/check-full.sh`.
- Point 2: review only, until step 4.3. No check tells a new cargo-only check from a tool of
  point 3. A recipe that joins `check-full` fails `ci_gate_recipes` until `BAZEL_PARTS` pairs
  it with a part of `bazel/check-full.sh`; that the part really runs the recipe is for
  review (ADR-20261204-1907, Enforcement). Every change to a workflow waits for the code owner
  (`.github/CODEOWNERS`). One to the `justfile`, or to a file of `xtask/` that CODEOWNERS gives no
  owner, waits for the reviewer app's approval (ADR-20261222-1353), and a rule path's change is
  also judged by the ratchet (ADR-0022). After steps 4.2 and 4.3 there are no cargo jobs or recipes
  left to extend, so a new cargo check means a new job or file, which review sees.
- Points 3 and 5: review. Once step 4.2 builds point 5's runner choice,
  `xtask/tests/workflow_runners.rs` pins it. Four texts state the switch-back rule without
  its end: AGENTS.md ("Be pragmatic"), the reviewer's prompts
  (`.claude/skills/review-pr/SKILL.md` and `ci.md`) and the `chief-of-staff` skill. They
  hold while the migration runs, so they stay as they are until step 4.2. #946's pull
  request, which ends the switch back, updates them to say that a switch back ends with its
  old path.
- Point 4: issues #944, #945, #946 and #947, and #402. The code owner approves each
  change to `.github/`. The `justfile` and the scripts in `bazel/` have no owner: the reviewer app
  approves a change to them (ADR-20261222-1353).

## Consequences

- **A check is written once,** as a Bazel target, and agents check a tree locally the way CI
  does. The tests that pin the cargo path to the `justfile` go with it.
- **Cargo must still build the workspace,** for cargo-gamma, Miri, rust-analyzer and the tools
  of point 3. **Known gap, from step 4.2 on:** no pull request's check builds the workspace
  with cargo, beyond the crates that the tool jobs of point 3 build, such as xtask and
  task-model in `pr body`. Today cargo steps such as the determinism hash and `bare metal`
  build the rest on every pull request. A change that breaks cargo's build but not Bazel's
  then passes the gate, for example a test that reads a path only Bazel's runfiles provide.
  It fails the next run of Miri or cargo-gamma that builds what it broke, after the merge,
  and it breaks rust-analyzer.
  `cargo_package` refuses the manifest shapes it does not model (ADR-20261204-1031,
  Enforcement, point 1), which keeps the two definitions close, but nothing refuses an input
  that only Bazel provides. Nothing is built for this in advance (ADR-20261204-1959, point 1);
  if it happens, a check follows (ADR-0020).
- **A fault in Bazel blocks every pull request** until it is fixed or reverted, from step 4.2
  on. Today, deleting the switch moves Linux CI back to cargo. That switch back is what
  point 5 gives up, a loosening that the maintainer decides.
- **The two build definitions stay:** `Cargo.toml` and each `BUILD.bazel` (ADR-20261204-1031,
  Consequences). `Cargo.toml` is Bazel's input and also cargo's, for the tools of point 3, so
  the two do not merge when cargo's checks retire. #533 is one gap between them.
- **Forks build cold** once their gate runs on Bazel (ADR-20261205-1214, point 3).
- **The jobs of point 3 keep their cargo build of xtask,** as today. ADR-20261205-1214's plan
  to build xtask with Bazel there is dropped.
- **To build:** steps 4.1 to 4.3.

## Alternatives considered

- **Keep cargo as the source of truth, and the switch back to it for good**
  (ADR-20261204-1031 and ADR-20261205-1214 as written). The gate's checks would stay written
  twice, and agents would keep two ways to check a tree. A switch back is only worth having
  while its path still works, so the cargo path would need its own checks kept up too. The
  maintainer's ruling replaces it.
- **A new toggle for a fault in Bazel,** such as a second build path kept behind a variable:
  an extra toggle (ADR-20261204-1959, point 2), and the cargo path again by another name.
- **Remove the cargo forms now,** before their Bazel forms exist. CI would lose the
  determinism hash, the bare-metal build, the lints' UI tests, test integrity, check-pr and the
  ratchet's guardrails. A pull request that removes a check blocks (AGENTS.md, "Be
  pragmatic"; ADR-20261202-1638).
- **Every tool on Bazel too,** as ADR-20261205-1214, point 2, planned for CI's tool jobs. That
  would give one build path for everything, but every claim, issue and PR body would start a
  Bazel server, for tools that check no code. The maintainer may prefer it; this ADR proposes
  cargo for them.
- **A cargo build of the workspace on every pull request,** such as
  `cargo check --workspace --all-targets`, to close the known gap. It would be a second check
  of every pull request, on cargo, which is what the ruling retires. It waits until the gap
  causes a failure.
- **rust-analyzer from Bazel** (rules_rust's `gen_rust_project`): one more generated file, for
  editors that decide nothing.
- **cargo-gamma or Miri under Bazel:** no driver exists for either.

## Evidence

- The maintainer's ruling of 2026-12-17, relayed by their supervisor session to the session
  that wrote this ADR.
- The table in Context, read on 2026-12-17 on `main` at ba349ba from `.github/workflows/`, the
  `justfile`, `.claude/settings.json`, `bazel/check.sh`, `bazel/check-full.sh`,
  `lints/BUILD.bazel` and `bazel/README.md`.
