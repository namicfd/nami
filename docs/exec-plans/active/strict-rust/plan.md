# Strict Rust: one way to write each thing

## Goal

Remove the choices that the toolchain leaves open and that agents make differently in every
session. The decisions and their reasons are in ADR-0033. The plan does four things:

- switches on the lints that pick one form and ban the other, with every firing fixed;
- adds bans and tidy rules that turn `[review]` rules of `docs/TIGER_STYLE.md` into checks;
- guards the tests against being weakened to make a change pass;
- adds the CI checks that test what the ADRs claim: rustdoc, a bare-metal build, Miri and a wider
  determinism matrix.

**Who approves.** Since ADR-0022, a PR that changes only rule paths and only adds to them merges
on the `ratchet` check's proof, without the code owner. The tidy and dylint tasks are written to
fit that class wherever their rule's fixes allow; the rest wait for the owner where they touch a
protected path (ADR-0008, ADR-0015). The table's last column says which, and why. It predates
ADR-20261222-1353, which took the owner off most of `xtask/` and `lints/`. A task that turns out
to be an edit says so in its PR, as the playbook says.

**Tasks are sized to one approval** (maintainer, 2026-11-29: "one task = one branch = one PR
stays; instead, plans size tasks to one approval"). Adjacent tasks that wait for the owner anyway
and share files are one task: a reviewer reads it in one sitting, and one agent session can finish
it. The tasks that merge on the ratchet's proof stay on their own, so that none of them waits for
the owner.

## Rules for every task

- **A lint or rule lands with its firings fixed,** in the same PR, in every crate it applies to,
  `xtask/` included (AGENTS.md, When a check is missing). Never narrow it to make it pass.
- **A task with parts puts each part in commits of its own,** in the order of its section, so
  that a reviewer can read them one at a time.
- **A new clippy lint or ban gets a planted violation** in the harness of guardrails task
  `clippy-fixtures`, and the task's acceptance test names it.
- **A new tidy rule** follows `docs/playbooks/add-a-guardrail.md`: a row in the registry, two
  fixtures (for a workspace rule, a case in `broken_workspace()`, and a workspace case if its
  code is in a rule path, as [File-tree rules](#file-tree-rules) says). `cargo xtask rules`
  shows the result; nothing is committed for it (ADR-20261201-1517).
- **A source rule is written additively** in the existing module that parses its input
  (`rust_source.rs`, `tokens.rs`, `text.rs`, `docs.rs`): new functions beside the old code, one
  dispatch call, no new constant and no `use` added to an existing file (ADR-0022, point 2). It
  is not tagged in `docs/TIGER_STYLE.md`, which is core: `retag-style-guide` tags them all in one
  owner-reviewed PR, unless #77 has moved the tags out of the style guide by then.
- **The lint tasks touch the core anyway** (`Cargo.toml`, `clippy.toml`), so they retag the style
  guide in the same PR.
- **A CI task's acceptance test reads the workflow** it changes, in `xtask/tests/workflows.rs`,
  which the first such task creates. CI sets `passes` only from tests that exist and run, so a
  job name is never an acceptance name.
- **A rule is stricter than the style guide's current wording only where ADR-0033 says so.**
  Anything else that a task finds it needs goes through a new ADR.

## Order

Most of the plan is one line, inserted into the guardrails chain between `doc-example-sync` and
`usize-alias`. A few tasks run beside it. Since 2026-12-05 M0 runs beside this plan too:
`m0-scaffold` waits only for `assertion-comment-shape`, and `miri` and `rustdoc-gate` wait for
M0's code where they share its paths. A `*` marks the tasks that merge on the ratchet's proof:

```
clippy-fixtures ── doc-example-sync ──┬─ rustfmt-nightly ── lints-shadowing-visibility
claim-session-id (m0-advection) ──────┘
lints-shadowing-visibility ── lints-paths-docs ── comment-history ── lints-signatures-division
lints-signatures-division ── taskui-scaffold (tracking-view) ── naming-rules
naming-rules ── kernel-shape* ── assertion-comment-shape
assertion-comment-shape ─┬─ literal-and-cfg-forms* ──┐
                         ├─ same-type-params* ───────┴─ bans-and-file-rules ── rustdoc-gate
                         ├─ test-integrity ── miri ── rustdoc-gate (beside them)
                         └─ m0-scaffold (m0-advection): M0 runs beside this plan
same-type-params* ── test-cheat-lints* (beside the bans and rustdoc-gate)
m0-riemann, m0-reconstruct, m0-update, m0-integrator (m0-advection) ── miri
m0-restart, m0-wire-references (m0-advection) ── rustdoc-gate
m0b-select, m0b-no-alloc (m0b-higher-order) ── rustdoc-gate
ndf-crate, test-binaries, ndf-container, outputs-checkpoint (outputs) ── rustdoc-gate
viewer-headless, viewer-shell (viewer) ── rustdoc-gate
rustdoc-gate ── m1-example (m1-burgers) ── outputs-cast (outputs)
rustdoc-gate ── viewer-window ── profile-view (viewer)
m0-style-guide (m0-advection) ── determinism-hash ── alloc-after-init (guardrails) ── rustdoc-gate
miri ── hermetic-guard (hermetic-bazel)
bans-and-file-rules, hermetic-guard ── taskui-task-model (hermetic-bazel) ── rustdoc-gate
test-integrity ── thresholds-file (m0-advection)
rustdoc-gate ── markdown-title* ── retag-style-guide (also after test-cheat-lints)
retag-style-guide ── review-tag-ratchet* ── usize-alias (guardrails)
determinism-hash (guardrails) ── determinism-matrix ── rustdoc-gate, m1-example (m1-burgers)
```

- **Why most of it is one line.** Almost every task shares a path with each of the others: most
  of `xtask/src` for the lint tasks, `xtask/src/tidy/registry.rs` and `docs/RULES.md` for the
  rules, and `Cargo.toml` for `rustdoc-gate`. Unfinished tasks that may run at the same time own
  disjoint paths (ADR-0011), so these need an order, though any order would do. Only taking the
  shared files out of `owner_paths` would widen it, and the guardrails plan leaves that to the
  maintainer.
- **The real dependencies.** The lint tasks need the two harnesses of `clippy-fixtures` and
  `doc-example-sync`. `rustdoc-gate`'s doctest attribute is part of the crate headers that the
  same task checks. `retag-style-guide` tags rules that must exist, and `review-tag-ratchet`
  counts what it leaves. The first CI task in the line creates `xtask/tests/workflows.rs`, which
  the later CI tasks extend: tracking-view's `taskui-scaffold`, or `test-integrity` if the
  scaffold leaves the line. `bans-and-file-rules` waits for `same-type-params`, so that its
  `kernels::math::min` and `max`, two adjacent `f64` parameters that are not symmetric, are
  written under that lint. The rest of the order only keeps tasks with a shared path apart.
- **This plan goes before the M0 plan (#49)** (maintainer, 2026-11-28), so that M0's code is
  written under the new rules. Until #115, M0's `m0-scaffold` waited for the last task of the
  chain.
- **Narrowed on 2026-11-29** (#115). `m0-scaffold` waits only for the tasks whose rule checks code
  in `crates/`, or that own a path in `crates/` that M0 also edits, and for the guards against
  weakened tests, so that M0's acceptance tests are held to them from the start. It depends on
  `rustdoc-gate`, `miri` and `test-cheat-lints` (the last since 2026-12-03, when it left the
  line), and through them on every task of this plan except `markdown-title`,
  `retag-style-guide`, `review-tag-ratchet` and `determinism-matrix`.
- **Regrouped on 2026-11-29,** to size tasks to one approval: 33 tasks became 21, and the owner
  approvals went from 27 to 15. Every acceptance test is kept, and M0 still waits for every task
  that checks `crates/`. Each merged task keeps its parts' text below. The order changed only
  where parts had to become adjacent: `escape-hatch-bans` joined `float-minmax-ban` after
  `same-type-params`, `crate-header` joined `rustdoc-gate` at the end of the line, and
  `repo-hygiene` and `orphan-modules` now come before `cross-ref`, `miri` now comes after
  `mutants-required` instead of before it, and the way-out messages, now part of
  `test-integrity`, come before `miri` instead of after it. The kept IDs are those that
  other plans name (`rustfmt-nightly`, `miri`, `rustdoc-gate`) and `test-integrity`.
- **M0 no longer waits for this plan (2026-12-05).** The maintainer made M0 the main focus, asked
  through his supervisor session: M0 starts now, and this plan continues beside it, one task at
  a time. This replaces the waits that the bullets above and below describe. Where the plans
  share a path, M0 goes first: `m0-scaffold` waits for `assertion-comment-shape`, whose
  `xtask/tests` holds the scaffold's `crate_graph.rs`; `miri`, which owns `crates/base` and the
  manifest and every source file of `crates/kernels` but `math.rs`, waits for every M0 task
  that owns one of them but `m0-style-guide`: `m0-riemann`, `m0-reconstruct`, `m0-update` and
  `m0-integrator`, and through them `m0-scaffold`, `m0-rows` and `m0-system`; and `rustdoc-gate`, which owns all of
  `crates`, waits for every M0 code task: `m0-restart` and `m0-wire-references` directly, and
  `m0-style-guide`, which edits `update.rs`, through guardrails' `determinism-hash` and
  `alloc-after-init` (since 2026-12-07, below). `m0-style-guide` comes after `miri`. So
  `rustdoc-gate` and everything after it, guardrails' `usize-alias` and
  tracking-view's `taskui-model` included, wait for that code. The cost: a rule of this plan
  that lands after M0 code fires on it, and its PR fixes that code in the same PR, never
  narrowing the rule. Since 2026-12-15 `rustdoc-gate` also waits for M0b
  (`docs/exec-plans/active/m0b-higher-order/plan.md`), through `m0b-select` and
  `m0b-no-alloc`, for the same reason. Since 2026-12-22 (Dave's decision: `rustdoc-gate` is
  done now) it waits, of the M1, outputs and viewer plans, only for the tasks that had merged or
  were in flight by then, the last of them `outputs-checkpoint` and `viewer-shell`. M1's
  `m1-example`, the outputs plan's `outputs-cast` and the viewer's `viewer-window` and
  `profile-view` come after it, and so does M2. `determinism-matrix` comes before it.
  - **Which rules, and where their fixes land.** The rules of `literal-and-cfg-forms`,
    `same-type-params`, `test-cheat-lints` and `bans-and-file-rules` here, and of guardrails'
    `usize-alias` and `recursion-cross-crate`, check `crates/` and can land after M0 code. None
    of these tasks owns M0's files in `crates/` (the bans own only `math.rs`); the bans share
    only `docs/TIGER_STYLE.md` and `xtask/src/tidy/rust_source.rs` with M0's `m0-style-guide`,
    and the two guardrails tasks only `docs/TIGER_STYLE.md`. It comes after the bans and, since 2026-12-07, before the two guardrails tasks. The
    first four wait for no M0 task; the two guardrails tasks come after all of M0's code
    tasks, through `rustdoc-gate`. So each fixes its
    firings in M0's files in its own PR, outside its `owner_paths`. `check-pr` lists such files only as advice (`docs/exec-plans/README.md`), and
    a file that an M0 task in flight also edits conflicts at merge, which whichever PR lands
    second resolves by merging `main`. This is a known gap in the owner-path order. It closes
    as these tasks land, the last of them `recursion-cross-crate`. `miri` is ordered after the
    M0 code it owns but `m0-style-guide`'s, and `rustdoc-gate` after all of it, as above.
  - **Reordered on 2026-12-07.** `rustdoc-gate` waits for guardrails' `alloc-after-init`, and
    through it for `determinism-hash` and M0's `m0-style-guide`, which used to come after the
    gate at the end of the guardrails chain. They stood there for shared files only
    (`TIGER_STYLE.md`, `registry.rs`, `ci.yml`, `xtask/tests/workflows.rs`, `crates`), and
    `m0-style-guide`'s place predated the rule above that M0 goes first. The gate was waiting
    anyway: `m0-restart` and `m0-wire-references` have merged, and it still waits for
    hermetic-bazel's `taskui-task-model`. The three now run in that wait, beside the hermetic
    tasks. `determinism-matrix` now waits for `rustdoc-gate` as well as `determinism-hash`,
    since both own `xtask/tests/workflows.rs` and the gate no longer comes before the hash.
    Since 2026-12-17 the two are ordered the other way round: `rustdoc-gate` waits for
    `determinism-matrix` (above).
  - **The guard against weakened tests.** M0 no longer waits for `test-integrity` through
    `rustdoc-gate`. M0's `thresholds-file`, and so the reference tasks after it, wait for it
    directly, so that the tolerances are guarded from the start. The other M0 tasks that land
    before it are not guarded against weakening an earlier M0 test; `test-integrity` closes
    that gap, and it runs beside `m0-scaffold`, one task after `assertion-comment-shape`.
- **Beside M0 (before 2026-12-05).** Only `markdown-title`, `retag-style-guide` and
  `review-tag-ratchet`, which check documents, and none of which owns a path of M0's code.
  `retag-style-guide` and M0's `m0-style-guide` both own `docs/TIGER_STYLE.md`; since
  2026-12-07 `m0-style-guide` comes before `rustdoc-gate`, and so before `retag-style-guide`.
- **Beside the line.** `test-integrity` and `miri` share no path with `literal-and-cfg-forms`,
  `same-type-params` or `test-cheat-lints`, so they run at the same time as those, and `miri`
  shares none with `bans-and-file-rules` either. The bans wait for `test-integrity`, so that the
  guard against weakened tests is in place before they fix firings in test code; `rustdoc-gate`,
  which owns all of `crates`, comes after `miri` and the bans. Whichever of the bans and `miri`
  lands second meets the other: the bans fix a firing in code that landed before them, as the
  paragraph after this list says for firings that the scan missed, and code that lands after
  the bans follows them. `claim-session-id` edits only `xtask/src/hook.rs` and
  `xtask/src/task.rs`, so it runs beside `clippy-fixtures`.
  `rustfmt-nightly` waits for it, because the reformat touches every file.
- **`comment-history` added on 2026-12-01** (maintainer: "plan this out and add it as tasks"),
  after a survey of every comment in the tree. It comes right after `lints-paths-docs`, because
  `rustfmt-nightly` (which rewraps every comment), `lints-shadowing-visibility` and
  `lints-paths-docs` were already in flight, and before the rest, so that the history tags are
  gone, and the rule stops new ones, as early as the line allows. It stays a task of its own,
  though the owner approves it anyway: folding it into a task in flight would change that
  task's scope, and folding it into `lints-signatures-division` would bury a diff of comments in
  one of code.
- **Merged on 2026-12-02,** to cut approvals further (maintainer, 2026-12-02: one task is still
  one branch and one PR, and approvals go down by merging consecutive tasks where that makes
  sense, not by bundling tasks into one PR). Three pairs of tasks that wait for the owner anyway
  and follow each other became one task each: `escape-and-float-bans` and `file-tree-rules` are
  `bans-and-file-rules`, `citations-exist` joined `rustdoc-gate`, and `mutants-required` joined
  `miri`. 22 tasks became 19, and the owner approvals went from 16 to 13. Every acceptance test
  is kept, and each merged task keeps its parts' text below. One edge turned round: `miri` now
  comes before the bans instead of after them. The open tasks up to `rustdoc-gate` and `miri`,
  from `lints-paths-docs` on, went from 13 steps to 11, so M0 starts at step 12 instead of 14:
  the merges save one step, and the turned edge saves the other, since `miri` no longer stands
  between the bans and the citations. The other tasks stay apart:
  - the ratchet tasks (`*`), so that none of them waits for the owner (ADR-20261201-1512,
    point 4);
  - `lints-signatures-division` and `naming-rules`, because a scan on 2026-12-02 found about 330
    and 285 firings, each already the size of `lints-shadowing-visibility` (206 firings, a diff of
    about 1,500 lines);
  - `assertion-comment-shape`, a sweep of about 140 assertions, and `test-integrity` after it, a
    new command and gate: two different kinds of change;
  - `test-integrity`, `miri`, `bans-and-file-rules` and `rustdoc-gate`, which then followed each
    other and shared files: after the three merges above, merging any two of them would no
    longer read in one sitting, or would mix a new gate with a sweep;
  - `retag-style-guide`, whose neighbours are ratchet tasks.
- **Two tracking-view tasks joined this line on 2026-12-02 and left it the same day.** The
  maintainer first moved the scaffold between `lints-signatures-division` and `naming-rules`
  (start it as soon as possible), with a fallback: if it stalls, it is taken out of the line, so
  that this plan and M0 continue. It stalled the same day, because no dylint nightly builds gpui
  with the lints' source unchanged (#288), and left the line; the tracking-view plan's
  `lints-nightly-port`, which moves the lints to such a nightly, was added for it. The
  maintainer then decided on #288 (2026-12-02, option (a')) that the port and then the scaffold
  go into the line right after `lints-signatures-division`, with the same fallback for either.
  The port stalled on 2026-12-02: on `nightly-2026-10-01` 5 of the lints' 15 UI cases change
  (#309). By the fallback both left the line again.
- **`taskui-scaffold` is back in this line since 2026-12-03,** between
  `lints-signatures-division` and `naming-rules`, without the port. The maintainer decided on
  #309 (2026-12-03): "(b) now, (a) as the final goal. For now the lints stay on the current
  nightly and `just dylint` skips `apps/`, so taskui can proceed without the port." So the
  scaffold makes `cargo xtask dylint` skip `taskui`, under a policy ADR of its own that amends
  ADR-20261201-2115 until the port, and the port, goal (a), stays out of the line, after
  guardrails' `recursion-cross-crate`; nothing here waits for it.
  - Every task of this line from `naming-rules` on, M0's `m0-scaffold`, and the guardrails tasks
    from `usize-alias` on wait for the scaffold, and for the code owner's approval of it. M0
    starts one step later than before; the maintainer accepted two on #288.
  - The scaffold owns paths this line owns: the root `Cargo.toml`, `Cargo.lock`, the `justfile`,
    `ci.yml`, `xtask/tests/workflows.rs`, `xtask/src/dylint.rs` and `docs/design`. So it sits
    in the line, not beside it. The tracking-view plan gives each edge.
  - The tasks of this line whose rules check code, `naming-rules` to `rustdoc-gate` except
    `test-integrity`, `miri`, `same-type-params` and `test-cheat-lints`, own `apps/taskui/src`
    and `apps/taskui/tests`, where they fix their rules' firings, and tracking-view's
    `taskui-model` waits for `rustdoc-gate`, so validation keeps the two plans' edits to those
    paths apart. The dylint lints skip `taskui` until the port, so the two dylint tasks have no
    firing there to fix and do not own those paths (since 2026-12-03).
  - If the scaffold stalls, a plan change takes it out of the line again, and `naming-rules`
    waits for `lints-signatures-division`.
- **Re-planned for parallelism on 2026-12-03.** The maintainer asked, relayed by his supervisor
  session: "whenever we're planning tasks, we want to optimise for maximum parallelism. for
  large chains of small changes, we might want to consider merging them into a single task."
  No task changed what it builds; two shared paths that a task did not need were dropped, and
  three edges went with them:
  - `same-type-params` and `test-cheat-lints` no longer own `xtask/src/tidy/registry.rs`,
    `docs/RULES.md`, `apps/taskui/src` or `apps/taskui/tests`. A dylint lint has no row in the
    registry (tidy reads the lints from `lints/src`), nothing commits `docs/RULES.md`
    (ADR-20261201-1517), and the dylint lints skip `taskui` until the port. So the two run as
    a line of their own after `assertion-comment-shape`, beside `literal-and-cfg-forms`, the
    bans and `rustdoc-gate`. `m0-scaffold` and `retag-style-guide` name `test-cheat-lints`,
    since it no longer comes before them through the line.
  - `miri` owns the files of `crates/kernels` except `crates/kernels/src/math.rs`, which only
    `bans-and-file-rules` edits; its three tests are plain arithmetic that Miri runs. So the
    bans no longer wait for `miri`, and `rustdoc-gate` waits for both. The bans name
    `test-integrity` instead, which they used to wait for through `miri`, so that the guard
    against weakened tests still lands before they fix firings in test code.
  - The open tasks up to `m0-scaffold`, counted from `naming-rules`, went from 9 steps to 7, and
    after `assertion-comment-shape` three lines run at once instead of two.
  - No tasks were merged. Every chain left before M0 holds either tasks that merge on the
    ratchet's proof, which stay on their own (ADR-20261201-1512, point 4), or the large owner
    tasks `test-integrity`, `miri`, `bans-and-file-rules` and `rustdoc-gate`, which the merge of
    2026-12-02 above kept apart.
- **Why before `usize-alias`.** The lints are cheap while `crates/` is small. Every line that the
  first equation-system plan writes before them is a line that a lint task has to fix. The two
  dylint gaps and the glossary cost the same whenever they land.

The Approval column comes from a scan of the tree on 2026-11-28 for what each rule would report.
"Ratchet" means the task's rule fires nowhere outside the rule paths and unowned files of
`crates/`, so its PR can be additive. A rule whose fixes reach core files is "owner", and those
files are in its `owner_paths`. If a task finds firings that the scan missed, it fixes them, adds
their files to the PR, and asks for the owner; it never narrows the rule.

| # | Task | Parts (the tasks before 2026-11-29 and 2026-12-02) | Mechanism | Approval |
|---|---|---|---|---|
| 1 | `rustfmt-nightly` | `rustfmt-nightly`, `lints-zero-cost` | rustfmt, hook, lint table | owner |
| 2 | `lints-shadowing-visibility` | `lints-shadowing`, `lints-visibility` | lint table | owner |
| 3 | `lints-paths-docs` | `lints-paths`, `lints-docs` | lint table | owner |
| 4 | `comment-history` | (2026-12-01) | tidy rule, comment fixes | owner (about 245 comments in `xtask/` and `lints/`, 2 crate docs) |
| 5 | `lints-signatures-division` | `lints-signatures`, `lints-integer-division` | lint table, `clippy.toml`, `base` helpers | owner |
| 6 | `naming-rules` | `lints-ident-length`, `tidy-naming` | `clippy.toml`, tidy rules | owner (fixes in `xtask/` and `lints/`) |
| 7 | `kernel-shape` | | tidy rule | ratchet |
| 8 | `assertion-comment-shape` | `assertion-shape`, `comment-sentence` | tidy rules | owner (about 140 assertions and 2 comments in `xtask/`) |
| 9 | `literal-and-cfg-forms` | | tidy rules | ratchet |
| 10 | `same-type-params` | | dylint lint | ratchet |
| 11 | `test-cheat-lints` | | dylint lints | ratchet |
| 12 | `test-integrity` | `test-integrity`, `way-out-messages` | xtask command, hook, CI | owner |
| 13 | `miri` | `miri`, `bare-metal-build` (`mutants-required` withdrawn, ADR-20261204-2002) | CI | owner |
| 14 | `bans-and-file-rules` | `escape-and-float-bans` (`escape-hatch-bans`, `float-minmax-ban`); `file-tree-rules` (`repo-hygiene`, `orphan-modules`); `ignore-reason` in `cfg_attr` | `clippy.toml`, tidy ban table, `kernels::math`, workspace rules, tidy rule | owner |
| 15 | `rustdoc-gate` | `citations-exist` (`cross-ref`, `expect-cites-record`); `crate-header`, `rustdoc-gate` | tidy rules, the Bazel gate, crate headers | owner (citations need the tree as context; the headers touch `crates/reference`) |
| 16 | `markdown-title` | | tidy rule | ratchet |
| 17 | `retag-style-guide` | | style guide | owner |
| 18 | `review-tag-ratchet` | | tidy rule | ratchet |
| 19 | `determinism-matrix` | | CI (after `determinism-hash`, and before `rustdoc-gate` since 2026-12-17) | owner |

`miri` no longer makes `mutants (diff)` a required check. On 2026-12-05, after
ADR-20261204-2002, which turned mutation testing on pull requests off and removed `mutants.yml`,
that part was withdrawn; ADR-20261204-1926 (#443) keeps mutation testing off pull requests.

## Tasks

### rustfmt-nightly

Two parts: the nightly formatter with the reformat, then the one-form lints that fire at most a
few times.

#### Nightly rustfmt

Format with the nightly rustfmt of `lints/rust-toolchain.toml` (ADR-0033, point 6), and
reformat the tree in the same PR.

- `rustfmt.toml`: keep the current options and add `style_edition = "2024"`,
  `imports_granularity = "Module"`, `group_imports = "StdExternalCrate"`,
  `reorder_impl_items = true`, `wrap_comments = true`, `comment_width = 100`,
  `format_code_in_doc_comments = true`, `normalize_doc_attributes = true`,
  `format_macro_matchers = true`, `hex_literal_case = "Upper"`, `error_on_line_overflow = true`
  and `error_on_unformatted = true`. Replace the stable-only comment with a reference to ADR-0033.
- `just fmt` and `just fmt-check`, the edit hook (`cargo xtask hook post-edit`) and CI call
  `cargo +<pinned nightly> fmt`. Read the pin from `lints/rust-toolchain.toml`; never write it
  twice.
- `cargo xtask doctor` reports a missing nightly rustfmt with the command that installs it.
- No blame ignore list, so the reformat needs no commit of its own for blame
  (ADR-20261202-0710).

Acceptance: the hook test shows that the edit hook formats with the pinned nightly, and the
doctor test that a missing one is reported.

Out of scope: options that change code rather than layout (`use_try_shorthand` stays as it is).

#### Zero-cost lints

Switch on the lints of ADR-0033, point 2, that fire at most a few times:
`unseparated_literal_suffix`, `mod_module_files`, `ambiguous_negative_literals`,
`else_if_without_else`, `impl_trait_in_params`, `doc_paragraphs_missing_punctuation`,
`unused_qualifications`, `shadow_same`, and the rustc lints `missing_debug_implementations`,
`redundant_lifetimes` and `unused_lifetimes`. Fix the firings: 7 `else if` chains, 3 `impl Trait`
parameters (one in `crates/alloc-guard`), 4 qualified paths and 2 `shadow_same`.

Add the comment block of ADR-0033, point 4, to the lint table: each lint that is kept off, and
why. Change the `TIGER_STYLE.md` examples that use `impl Trait` in a parameter.

### lints-shadowing-visibility

#### Shadowing

Switch on `shadow_reuse` and fix its 157 firings in `xtask/` by naming each stage of a value.
Rewrite `TIGER_STYLE.md`, Scope and size: no shadowing at all (ADR-0033, point 2), tagged with
the three `shadow_*` lints.

#### Visibility

Switch on `unreachable_pub` and fix its 49 firings in `xtask/`: an item that is reachable only
inside its crate is `pub(crate)`. Items that the integration tests in `xtask/tests` use stay
`pub`.

### lints-paths-docs

#### Paths

Switch on `absolute_paths` with the default `absolute-paths-max-segments` and fix its 223
firings in `xtask/`: import the item, or its module, and write the short name. Prefer importing
the module where the item name alone is ambiguous (`fs::read`, `io::Error`).

#### Doc comments

Switch on `missing_docs_in_private_items` and `too_long_first_doc_paragraph`, and fix their
firings: 3 in the nami crates, 140 in `xtask/`. A doc comment says what the item is for, in one
sentence first, and says something that the item's name and type do not: "One claimed task." on
`Claim` or "Its title." on `title` adds nothing (the survey of 2026-12-01 found about 150 such
docs; rewrite the ones in files this task already edits). Rewrite `TIGER_STYLE.md`'s "every
public item has a doc comment" to "every item, and it says what the name does not", tagged with
both lints.

While here, make true three docs that the survey found wrong: `xtask/fixtures/clippy/float_cmp.rs`
("bitwise equal", but `==` compares values), `xtask/fixtures/clippy/excessive_nesting.rs` ("Counts
down", which it does not), and the module doc of `crates/base/src/index.rs`, which says that no
other module may use `usize`, although tidy allows it in private constants.

### comment-history

The tidy rule that keeps history out of comments, with the clean-up of the comments that hold
it, and the comments that the survey of 2026-12-01 found wrong. The survey classified all 3,257
comment blocks on `main`: no narration, about 245 lines of history, about 10 wrong comments.

#### The rule

Tidy rule `comment-history`, in `text.rs` beside `debt-marker`: a Rust comment (`//`, `///`,
`//!`) holds no issue or pull request number (`#<digits>`) and no review round (`round <n>`,
`rounds <n>`), outside code (`TIGER_STYLE.md`, Comments, docs and commits). Each block of one
kind on consecutive lines is matched as one text, because rustfmt's wrapping can split "round"
from its number. Code is each code span, read as Markdown reads it: a run of backticks opens a
span that the next run of the same length closes, within its paragraph. In a doc comment, the
lines of a fenced block are code too, but only when a matching fence closes it. Unlike Markdown,
a fence that nothing closes is plain text, and a `//` comment, which is not rendered, has no
fences: either would let one stray line hide the rest of its block. Exempt:
`lints/ui/`, whose files are compiler test input, and the `// path:` line of fixtures. The
message says how to fix it: drop the reference and keep the reason; history goes in the commit
message, a reason that outlives the change cites an ADR, and open work is a task.

"review of" and "'s review" without a number are left to review: the review code uses them for
what it does ("the reviewer app's review of the head"), and with a number `#<digits>` reports
them already.

The style guide states the rule since the maintainer's decision of 2026-12-01, so the rule needs
no ADR. `retag-style-guide` tags it, and keeps `[review]` on the bullet for history that names
no number, which tidy does not see.

#### The clean-up

The rule fires today on about 245 comment lines, 68 of them test `Goal:` lines: about 110
review tags such as "(review of #57, round 14)" or "(#98's review)", most in `xtask/src/ratchet/`,
`xtask/src/review/` and `xtask/tests/ratchet.rs`, and the rest bare numbers such as
"(issue #30)" or "(#129 was refused)". Fix each by deleting the reference. Rewrite a sentence
only where it makes no sense without it, such as "the exploit of #57's review": say what the
exploit was.

History that names no number is not the rule's to find. Fix the sentences the survey found:
`RULES_DOC` in `xtask/src/tidy/rules_doc.rs` ("was committed until"), `check_adr` in
`xtask/src/tidy/docs.rs` ("is no longer checked"), `refuse_rules_write` in
`xtask/src/tidy/cli.rs` ("wrote the document until") and the module doc of
`xtask/src/task/passes.rs` ("as it was under ADR-0017").

#### Wrong comments

Make each of these true:

- `flip_problems` in `xtask/src/task/passes.rs`: "Before the zip" names a `zip` that the
  function no longer has.
- The module doc of `xtask/src/ratchet/plant.rs`: cites ADR-0022, §6 (the review gate) for the
  placements, which are §3 and §4.
- The `GitHub` trait in `xtask/src/issue/github.rs`: "Every error says what failed and how to fix
  it", which "GitHub sent no string at …" does not.
- `Stamp::new` in `xtask/src/adr/identifier.rs`: leaves out the upper bound, year 9999.
- "`TIGER_STYLE.md`, Limits" in `xtask/src/tidy.rs` and `xtask/src/ratchet/tree.rs`: the
  section is "Put a limit on everything". `citations-exist` would report both later.
- The crate doc of `crates/solver/src/lib.rs`: describes `Solver::init` and a time loop, which do
  not exist yet. Describe what exists; what is planned lives in the M0 plan.
- The crate doc of `crates/reference/src/lib.rs`: cites `tools/reference-gen/`, which does not
  exist. Say that it is planned.

Rewrite these two, which are right but too terse to read: "For the CI log only" in the failed-job
loop of `xtask/src/queue.rs`, and "Without a class, no hunk can be told exempt" in
`xtask/src/ratchet/mutants.rs`.

Out of scope: the three wrong docs in the clippy fixtures and `crates/base/src/index.rs`, which
`lints-paths-docs` fixes, and the about 150 doc comments that only restate their item's name,
which the reviewer flags where a change touches them (`.claude/agents/tigerstyle-reviewer.md`).

### lints-signatures-division

#### Signatures

`clippy.toml`: `max-fn-params-bools = 0` and `too-many-arguments-threshold = 4`. Workspace lints:
`fn_params_excessive_bools`, `let_underscore_untyped` and `renamed_function_params`. Fix the
firings, which a scan on 2026-12-02 counted (before `lints-paths-docs` and `comment-history`):
37 functions with `bool` parameters (an enum with two named variants instead), 43 functions with
5 to 7 parameters (a parameter struct), 128 untyped `let _ =` (one in `crates/base`) and 93
renamed trait parameters (two in `crates/alloc-guard`). Retag
`TIGER_STYLE.md`'s "pass options explicitly" and "make arguments impossible to mix up" rules
where the lints now cover them.

#### Integer division

Switch on `integer_division_remainder_used` (ADR-0033, point 2). Add `div_exact` and
`div_ceil` to `crates/base` for the count types, each asserting its contract: `div_exact`
asserts a zero remainder, and both assert a non-zero divisor. Fix the 26 firings in `xtask/` with
`div_euclid`, `rem_euclid` or `div_ceil`, whichever states the rounding that the code means.
Rewrite `TIGER_STYLE.md`, Off-by-one errors, and tag it with the lint.

### naming-rules

Two parts: the identifier lint, then the tidy rules, one of which checks the abbreviations.

#### Identifier length and abbreviations

`clippy.toml`: `min-ident-chars-threshold = 2`, with `allowed-idents-below-min-chars` set to
exactly the single-letter equation symbols that `TIGER_STYLE.md`, Naming, lists (`u`, `p`, `e`,
`c`, `q`, `f`); ADR-0033, point 3, allows no other short name, so the coordinates `x`, `y`,
`z`, `t` are renamed where they occur. The abbreviations the style guide forbids (`tmp`,
`temp`, `val`, `idx`, `buf`, `ctx`, `cfg`, `src`, `dst`, `cnt`, `res`, `ret`, `data`, `info`,
`ptr`) are tidy's `abbreviation` rule's alone, not `disallowed-names`, since that lint cannot
spare a name a trait chose (ADR-20261204-1501, point 3). Switch on `min_ident_chars`; fix its
firings, about 280 on 2026-12-02, 9 of them in `crates/kernels/src/reduce.rs`, and the 6 uses
of `info` as a whole name, which `abbreviation` reports. Closure parameters are names too: `|x|` over cells
becomes `|cell|`.

At threshold 2, a name of one or two characters is reported but for the six symbols and the
names `min_ident_chars` spares, such as a generic parameter, a name starting with `_`, or a
trait implementation's names that keep the trait's; `dt` and `dx` are reported. A kernel that needs a bare `dt` adds it to both `clippy.toml` and
Naming's list of symbols, which `short_names_are_naming_s_symbols` holds equal; `dt_max` passes. The tidy rule `abbreviation` below handles the forbidden abbreviations, whole
or in longer names.

#### Naming rules

Two tidy rules for `TIGER_STYLE.md`, Naming:

- `qualifier-last`: a name that a nami crate declares (a binding, parameter, field, function or
  constant) does not start with a qualifier: `max_`, `min_`, `num_`, `n_`, `total_`, `count_`,
  `first_`, `last_`, and the full spellings `maximum_`, `minimum_` and `number_of_`. The
  message gives the rewritten name (`wave_speed_max`). Test functions are
  exempt, because their names are sentences. On 2026-12-02 it fired once, on
  `count_allocation` in `crates/alloc-guard/src/lib.rs`, now `record_allocation`.
- `abbreviation`: a segment of a name that the code declares, split at `_` and at case changes,
  is not one of the abbreviations above, in any crate. Names the code only uses (`cfg`,
  `cfg_attr`, `BufReader`) are not its to choose, so they are exempt. Today it fires 11 times, in
  `xtask/src` (the ratchet, `task/passes.rs`, tidy's registry, assertions and `rust_source.rs`),
  `xtask/tests/ratchet.rs` and `lints/src/recursion.rs`.

Also check that a closure or `Fn` parameter is the last in its function's parameter list
(`callbacks-last`). `retag-style-guide` tags the three rules.

### kernel-shape

Tidy rule `kernel-shape` for `crates/kernels`, checking the template of
`crates/kernels/src/update.rs` (`TIGER_STYLE.md`, Numerical code):

- a public function takes no `self`;
- a public function asserts on each of its arguments before its first loop;
- a function with a `&mut [f64]` parameter asserts, after its last loop, that the slice is all
  finite (a call to `all_finite` on that parameter).

`update_pencil` in `crates/kernels/src/update.rs` passes all three, and the scan found no
firing elsewhere in `kernels`. Say in the rule's detail what a syntactic check cannot see: a
helper that asserts on the caller's behalf is not credited.

### assertion-comment-shape

Two tidy rules whose fixes are in core files of `xtask/`, so this task waits for the owner.

#### Assertion shape

Tidy rule `assertion-shape`, everywhere: `assert!(a == b)` and `assert!(a != b)` are
`assert_eq!` and `assert_ne!`, which print both sides, and `assert!(a && b)` is two assertions,
which say which part failed (`TIGER_STYLE.md`, Assertions). Comparisons of floats stay in
`assert!`, because `float_cmp` already covers them; the rule skips an operand that is a float
literal. It applies to every Rust file that tidy walks, except `lints/ui/`, whose files are
compiler test input. Today it fires about 110 times on `&&` and 34 times on `==` or `!=`, in 29
files of `xtask/src` and `xtask/tests`.

#### Comment sentences

Tidy rule `comment-sentence`, in `text.rs`: a `//` comment on a line of its own, and every
comment block, starts with a capital letter or a code span and ends with `.`, `:`, `?` or a code
block (`TIGER_STYLE.md`, Comments). End-of-line comments are exempt, as the style guide says, and
so are `lints/ui/` and the `// path:` line of fixtures. Today it fires on 2 comments, in
`xtask/src/ratchet/mutants.rs` and `xtask/src/task/passes.rs`.

Out of scope: a limit on file length. ADR-0033, point 10, says why it was left out.

### literal-and-cfg-forms

Two tidy rules:

- `float-literal-form`: a float literal with an exponent has a mantissa with a fractional part
  (`1.0e-12`, not `1e-12` or `1.e-12`), and none is written with a `_f64` suffix where its type
  is already fixed by an annotation. Decide in the task whether the second half is decidable
  without types; drop it if not, and say so in the rule's detail.
- `target-cfg`: `cfg(target_*)`, in an attribute or in `cfg!`, appears only in
  `crates/kernels/src/math.rs`, the one place where platform differences may be handled
  (ADR-0005). This is rust-lang's `pal` check.

Decided in the task:

- The suffix half of `float-literal-form` is dropped. It needs types in general (a function
  argument, a field or an operand), and the part that the syntax decides alone is small.
  ADR-0033, point 10, does not ask for it, and a new constraint would need a paragraph in
  `TIGER_STYLE.md` (ADR-0020). The rule's detail says so.
- `1.e-12` needs no rule: Rust reads it as `1`, `.` and a field `e`, which the compiler
  rejects.
- The test of `target-cfg` is `target_configuration_rule_fires`: the `abbreviation` rule
  rejects `cfg` in the name `target_cfg_rule_fires`.

### same-type-params

Dylint lint `nami_same_type_params`: a function in a nami crate with two adjacent parameters of
the same scalar type (`f64`, an integer type, `bool`) or the same newtype is reported
(`TIGER_STYLE.md`, Naming, "make arguments impossible to mix up"). Slices are out of scope: the
kernels take several `&[f64]` of different lengths, which their assertions check. With that
scope, it fires nowhere today.

A symmetric function such as `minmod(a, b)` opts out with a `# Symmetric` section in its doc
comment, which says why swapping the arguments gives the same result. An `#[expect]` would use up
the human-owned budget and need a record to cite (the rule `expect-cites-record` of
`rustdoc-gate`).

Declare it at `Deny`, so that the PR is additive. Its acceptance tests are the UI test and an
xtask test that it is declared at `Deny`, a test that cannot pass before the lint exists.
`retag-style-guide` tags the rule.

Built (2026-12-06): by then M0 and xtask had added code, and the lint fired on 36 pairs in 29
functions, many of them test helpers, in `kernels`, `mesh`, `solver`, `reference` and `xtask`.
The PR fixes them in the same change (AGENTS.md, "When a check is missing"), so it also touches
files outside the `owner_paths`, among them the protected `crates/reference/` and `xtask/`, and
waits for the code owner.

### test-cheat-lints

Two dylint lints against known ways of passing a test without doing the work:

- `nami_test_gate_in_body`: `cfg!(test)` or a `#[cfg(test)]` statement inside the body of a
  function that is not a test, so that code behaves differently under test;
- `nami_constant_eq`: a hand-written `PartialEq::eq` (or `PartialOrd`) whose body returns a
  constant.

Both are declared at `Deny`, and as for `same-type-params`, an xtask test checks that.

The first lint is `nami_test_gate_in_body`, in `test_gate_in_body.rs`, not `nami_cfg_test_in_body`:
tidy's `abbreviation` rule rejects `cfg` as a segment of a name that the code declares, and
`lints/src/lib.rs` declares the lint's module. The name says what the lint reports: a `test`
predicate that gates code inside a function body.

### test-integrity

Two parts: the check that guards the tests, then the one sentence that every gate failure ends
with, `test-integrity`'s own included.

#### Test integrity

`cargo xtask test-integrity --base <ref>` (ADR-0033, point 7). It reads the test items of the
base and of the head with `syn` and fails if the head:

- removes a `#[test]` function, or a file under a `tests/` directory;
- has fewer assertion macros in a test that exists in both;
- adds `#[cfg_attr(miri, ignore = "reason")]` to a test, the one allowed Miri skip
  (ADR-20261202-1021, point 1);
- names `miri` in a predicate anywhere else in the tree, or in any token of `crates/`, as the
  "Miri" bullet below says, or has an `include!`, a `path` attribute, or a Cargo target `path`
  or `build` that is not a `.rs` file the check reads, whether or not the PR added it; no label
  lifts this (ADR-20261202-1021, points 2 and 6);
- adds `#[ignore]` or `#[should_panic]`, bare or inside a `cfg_attr` with another predicate, or
  changes the predicate of one (ADR-20261202-1021, point 3);
- gains a skip under another `cfg` predicate in test code (ADR-20261202-1021, point 4);
- removes the `expected` string of a `should_panic` that a test keeps, or changes it to one that
  does not contain the old string (ADR-20261202-2046);
- changes a float literal inside a test, or the value of a constant whose name ends in
  `_TOLERANCE` or `_THRESHOLD`.

In the repository's own tools (`xtask/`, `task-model/` and `lints/`) a finding that the label
would lift is a note, which fails nothing (ADR-20261222-1326).

A test is identified by its crate, module path and name, so a renamed test counts as removed. A
`changes-tests` label lifts the check only if a code owner added it; reuse the trust rule of
`xtask/src/issue/trust.rs`. CI runs it on every PR as a required check, and the failure message
lists each finding and says how to ask for the label.

CI runs the base branch's `xtask` on the PR's tree, as the base gate does (ADR-0020), so that a
PR cannot weaken the check and a test in the same change.

This task adds to `xtask/tests/workflows.rs`, or creates it if tracking-view's `taskui-scaffold`
has left the line: tests that read `.github/workflows/` and check that a job runs a command, so
that CI tasks have acceptance tests that CI can run. Its test checks that the CI gate runs
`cargo xtask test-integrity`.

##### Skips under a `cfg` predicate

ADR-20261202-1021 decides this, and that when in doubt a change counts. This list is how the
check applies it; the task pins each entry with a fixture, and may add entries. Dropping an
entry or making one count less needs a policy ADR (ADR-20261202-1021).

- **Which files.** Every `.rs` file, `Cargo.toml`, `.cargo/config.toml` and `.cargo/config`
  below the repository root, in any directory, except under the root's `target/`,
  `lints/target/` and `.git/`, anchored there as the ratchet's tree walk does
  (`xtask/src/ratchet/tree.rs`). It is a walk of its own: tidy's skips every directory named
  `target` or `docs` at any depth, and Cargo compiles `tests/docs/main.rs` and
  `tests/target/main.rs`. The task's own fixtures that hold forbidden forms are not `.rs`
  files, or hold the forms in string literals; TOML fixtures carry the `.fixture` suffix, as
  `xtask/fixtures/tidy/` does, or are written into a temporary directory by the test.
- **Miri.** The check reads the tokens of each `.rs` file, test code included, and reports
  every identifier `miri`, raw (`r#miri`) or not, inside an attribute or a macro invocation,
  except the predicate of `#[cfg_attr(miri, ignore = "reason")]` with exactly that one
  attribute and a non-empty reason, directly on a test. Reading tokens means a macro
  invocation, nested `cfg_attr` or unusual delimiter hides nothing. In `crates/`, it also
  reports every other token that contains `miri` in any case, string literals and doc comments
  included, so that the plain way to read Miri's environment at run time fails; only the
  allowed attribute's reason is exempt, and plain comments, which are not tokens, are not read.
  Detecting Miri at run time without such a token is a known limit, left to review
  (ADR-20261202-1021, point 7). In each Cargo file the walk reads, it reports any `cfg(...)`
  key or value that names `miri`, and any `miri` in a `rustflags` entry (`--cfg miri`,
  `--cfg=miri`). No label lifts these findings. The allowed attribute, when the PR adds it to a
  test, is an added ignore and needs the label.
- **`include!` and `path`** are reported in each `.rs` file the same way, raw or not, as a bare
  `#[path]` or inside a `cfg_attr` at any depth, and so is a target `path` in a `Cargo.toml`
  (`[lib]`, `[[bin]]`, `[[test]]`, `[[bench]]`, `[[example]]`) or a `[package] build` that
  does not end in `.rs`. Every Cargo `path` (targets, `build`, `[dependencies]`,
  `[dev-dependencies]`, `[build-dependencies]`, inline or in the long `[dependencies.<name>]`
  form, the same tables under `[target.*]`, `[workspace.dependencies]`, `[workspace] members`
  as written, `[patch]` and `[replace]` entries, `[package] workspace`, and the dylint
  `[workspace.metadata.dylint] libraries` paths) is resolved against its manifest's directory,
  with `..` normalized, and reported if it is absolute, leaves the walked tree or lies under
  one of the walk's excluded directories (the root's `target/`, `lints/target/` and `.git/`).
  A member glob is not expanded; that is the known limit below. No label lifts these.
- **Symbolic links** are reported anywhere in the walked tree, and at the three excluded names
  too: the walk tests each of `target`, `lints/target` and `.git` for a link before it skips
  it, unlike `xtask/src/ratchet/tree.rs`, which lists such a link only when git tracks it or
  cannot say, and skips one that git reports untracked. So a link at any of those names is
  reported, not skipped. No label lifts these, so no path the check
  resolves passes through one.
- **Known limit.** Other routes through Cargo manifests and Cargo config (a member glob, source
  replacement, a `paths` override) are not checked; the code owner's review of every
  `Cargo.toml` and `.cargo/` change covers them. A build script (`build.rs`) that writes Rust
  source at build time, or emits `cargo:rustc-cfg=...`, is not checked either; under
  `crates/`, outside `crates/reference/`, only ordinary review guards it (ADR-20261202-1021,
  point 8).
- **Tests and test code.** A test is a function with `test` among its attributes, bare or
  inside a `cfg_attr` at any depth. Test code is every test, every module that encloses a test,
  every item in a module whose predicate names `test`, and every file under `tests/`.
- **Other predicates.** The condition of a `#[cfg(...)]`, of a `#[cfg_attr(...)]`, a `cfg` or
  `cfg_attr` nested in one, or a `cfg!`, in test code. The bare predicate `test` does not
  count. Each predicate is keyed by the place it gates. An item's place is the item,
  identified as tests are, plus its own predicates. Inside a function, a statement's or
  expression's place is its function, its position there (the statement's index, then the
  path of child indices down to the expression) and the tokens of the node it gates. A
  predicate is gained when its place has it in the head and the same place has no such
  predicate in the base. So a gate moved to another test, statement or assertion, added to the
  second of two identical assertions, or kept at its index over a replaced statement, is
  gained; a gate whose position shifts because of an edit above it counts too (when in doubt,
  it counts). A test new in the PR also gains the predicates of the modules that enclose it,
  except a gate of its own file, such as `#![cfg(unix)]`, that the base has unchanged in a
  file in a Cargo `tests/` directory (the `tests/` beside a `Cargo.toml` with `[package]`) or
  one that held a test on the base (ADR-20261206-1321). A test that the base also has gains
  each gate, held by the base, that now stands around it on every route of module declarations
  down to its file, where some route on the base lacked it: `mod common;` moved from an ungated
  file into one under `#![cfg(unix)]`, or the last ungated `mod common;` removed (#586).
- **When the check cannot decide,** for example an item it cannot identify or a macro it cannot
  read, it reports a gained skip.
- **Never a finding:** removing a predicate, an `ignore` or a `should_panic`, and changing only
  the string of `ignore = "..."`, under these rules; a `should_panic` removed from a test whose
  body then names `catch_unwind` or an identifier beginning with `spawn` is a finding under
  ADR-20261202-2046, point 5.

Five acceptance tests pin this list. In the first four, each failing case fails without the
label and passes with a code owner's, and each passing case passes without it:

- `added_configuration_attribute_ignore_needs_the_label`: fails for an added
  `#[cfg_attr(miri, ignore = "...")]` and a `should_panic` in a nested `cfg_attr`; passes for a
  changed reason and a removed Miri skip;
- `changed_ignore_predicate_needs_the_label`: fails for `cfg_attr(feature = "slow", ignore)`
  becoming `cfg_attr(any(feature = "slow", test), ignore)`, and becoming a bare `#[ignore]`;
- `gained_configuration_predicate_needs_the_label`: fails for `#[cfg(not(feature = "slow"))]`
  on a test and on its module, `if cfg!(feature = "slow") { return; }` in a test, and a new test
  in a module gated by `not(feature = "slow")`, the same gate moved from one test to another,
  from one assertion to another in one test, and kept at its index over a replaced assertion,
  and a gate added to the second of two identical assertions; passes for a new test in an
  unchanged `#[cfg(test)] mod tests`, an unchanged gate on a statement and a removed gate;
- `undecidable_change_counts_as_gained`: fails for a non-Miri predicate inside a macro
  invocation whose tokens the check cannot split into a predicate, and for a gate whose
  position shifted because a statement was inserted above it;
- `miri_outside_the_allowed_attribute_fails`: fails, with and without the label, whether added
  by the PR or already in the base, for `#[cfg(not(miri))]` on a test and on its module,
  `#[cfg(miri)] return;`, `if cfg!(miri) { return; }`, `cfg![miri]` and `cfg!{miri}` in an
  assertion, `#[cfg_attr(not(miri), test)]`, `#[cfg_attr(miri, cfg(any()))]`,
  `#[cfg_attr(any(miri, test), ignore)]`, `#[cfg_attr(miri, ignore)]` without a reason,
  `fn under_miri() -> bool { cfg!(miri) }` inside `mod tests`, in a module that encloses a
  test, in an `any(test, miri)` module and outside test code, `miri` inside a macro the check
  cannot parse, `#[cfg(r#miri)]`, `std::env::var("MIRI_SYSROOT")` in a test of `crates/`, a
  `[target.'cfg(miri)'.dependencies]` table in a `Cargo.toml`, a `cfg(miri)` in a
  `.cargo/config.toml`, a `#[cfg(miri)]` gate in a file at `crates/<crate>/tests/docs/main.rs`
  and at `crates/<crate>/tests/target/main.rs`, an `include!`, a `#[path]`, an `r#path`, a
  `#[cfg_attr(test, path = "x.txt")]`, a `[[test]] path = "tests/probe.txt"`, a
  `[package] build = "build.txt"`, a `[[bin]] path = "target/x.rs"`, a `cfg(miri)` in a legacy
  `.cargo/config`, a `rustflags = ["--cfg", "miri"]` and a `rustflags = ["--cfg=miri"]` in
  `.cargo/config.toml`, a `///` line naming Miri in `crates/`, a
  `[dev-dependencies] helper = { path = "target/helper" }`, the same in the long
  `[dev-dependencies.helper]` form and in `[workspace.dependencies]`, a `[patch]` entry and a
  `[workspace] members` entry under `target/`, a dependency `path` of `../../../outside`, an
  absolute dependency `path`, a symbolic link in the tree, a symbolic link named `target` at
  the root, a symbolic link at `lints/target`, and a symbolic link at `.git`; passes for the
  allowed attribute on a test, for a file under the root's `target/` that no Cargo `path`
  reaches, and for a dependency `path` inside the walked tree.

##### A weakened `should_panic`

ADR-20261202-2046 decides this. For a test in the base and the head, each `should_panic` it
keeps under the same predicate (the bare attribute, or a `cfg_attr` with the same predicate) is
compared by the value of its `expected` string, read through escapes and raw strings, with
`#[should_panic = "..."]` the same as `#[should_panic(expected = "...")]`. The head's string
must equal the base's or contain it; otherwise the test is weakened and needs the label. An
`expected` the check cannot read as a string literal counts as weakened unless its tokens are
unchanged, and so does a `should_panic` it cannot pair with exactly one of the base's. Removing
a `should_panic` from a test that the base and the head both have counts as weakened when the
test's body in the head names the identifier `catch_unwind` or any identifier beginning with
`spawn`, raw or not, at any path and inside a macro invocation, read as tokens
(ADR-20261202-2046, point 5). A non-literal `expected` whose tokens are unchanged but whose
expansion changes elsewhere, and a body that catches the panic without naming these, for
example through a helper or a macro defined outside the test, are known limits (point 6). The
task may add cases; dropping one or making one count less needs a policy ADR.

One acceptance test pins it. Each failing case fails without the label and passes with a code
owner's, and each passing case passes without it:

- `weakened_should_panic_expected_needs_the_label`: fails for
  `#[should_panic(expected = "time step must be positive")]` becoming `#[should_panic]`,
  `#[should_panic(expected = "must be")]`, `#[should_panic(expected = "")]` and
  `#[should_panic(expected = "time step must be finite")]`, for `#[should_panic = "x"]`
  becoming `#[should_panic]`, for
  `#[cfg_attr(feature = "slow", should_panic(expected = "x"))]` losing its `expected` under the
  same predicate, for an `expected` written as a macro invocation whose tokens changed, for a
  test whose head has two `should_panic` under one predicate, and for a `should_panic` removed
  from a test whose head body is `assert!(std::panic::catch_unwind(|| f()).is_err())`, the same
  with `catch_unwind` imported and called bare or spelled `r#catch_unwind`, and
  `assert!(std::thread::scope(|scope| scope.spawn(|| f()).join().is_err()))`, its
  `std::thread::Builder::new().spawn(...)` form, the same spelled `r#spawn`, and
  `std::thread::Builder::new().spawn_scoped(scope, || f())` inside `std::thread::scope` with
  its `join` asserted to fail; passes for an unchanged attribute, for an
  unchanged `expected` written as a macro invocation, for an `expected` added to a bare
  `should_panic`, for `"must be positive"` becoming `"time step must be positive"`, for
  `#[should_panic(expected = "x")]` becoming `#[should_panic = "x"]`, for `"x"` becoming `r"x"`
  or `"\x78"`, and for a removed `should_panic` whose body names neither `catch_unwind` nor an
  identifier beginning with `spawn`.

#### Way-out messages

The stop hook, tidy's summary line, `just check` and `cargo xtask test-integrity` end every
failure with one sentence, defined once in `xtask` (ADR-0033, point 8): "If the check, the test
or the reference is wrong, do not work around it: stop, and file it with `cargo xtask issue file
--kind bug`." Add the same sentence to AGENTS.md, When a check fails, in place of a longer one.

Out of scope: the stop hook's number of retries. ImpossibleBench suggests fewer, but that is a
decision for after the sentence has been measured.

### miri

Miri and the bare-metal build: two CI checks, which wait for the owner. It adds the toolchain's
target and may mark crate tests that Miri cannot run. Its first part, making `mutants (diff)` a
required check (the task `mutants-required` before 2026-12-02), was withdrawn on 2026-12-05:
ADR-20261204-2002 turned mutation testing on pull requests off and removed `mutants.yml`, and
ADR-20261204-1926 (#443) keeps it off. It owns the manifest and every source file of
`crates/kernels/src` except `math.rs`, which `bans-and-file-rules` edits beside it; Miri runs
`math.rs`'s three tests too. Since 2026-12-05 it waits for M0's
kernels tasks (`m0-riemann`, `m0-reconstruct`, `m0-update`, `m0-integrator`), and owns the
kernels source files they write (`m0-scaffold` creates them empty; `m0-update` also extends
`update.rs`), so that M0's edits to those files land first and Miri runs their tests; only
`m0-style-guide`'s edit of `update.rs` comes after it.

#### Miri and the bare-metal build

Two CI checks of `base`, `kernels` and `alloc-guard` beyond the stable host build.

##### Miri

A post-merge job runs the tests of `base`, `kernels` and `alloc-guard` under Miri on the pinned
nightly, with several seeds. `alloc-guard` holds the repository's only `unsafe` (ADR-0014). Tests
that Miri cannot run (time limits, I/O) are skipped with
`#[cfg_attr(miri, ignore = "why Miri cannot run it")]`. Each such skip counts as an added ignore
(ADR-20261202-1021), so the PR asks the code owner for the `changes-tests` label and lists the
skipped tests with their reasons. It is the only allowed Miri skip: `cfg!(miri)`, a
`#[cfg(miri)]` gate or any other mention of `miri` in a predicate fails `test-integrity`, and
no label lifts it, so a test cannot be made smaller under Miri, only skipped. The job runs the
three crates' whole test suites, with no test filter and no `--skip` (ADR-20261202-1021,
point 1). `post_merge_runs_miri_with_several_seeds` asserts that the post-merge workflow runs
`cargo miri test` for `base`, `kernels` and `alloc-guard` under several seeds, and that its
command line holds no test-name filter and no `--skip`.

libm's default `arch` feature computes `sqrt` with inline assembly, which Miri cannot run, so
the job builds libm with `force-soft-floats` (`--features libm/force-soft-floats`): its `sqrt`
is correctly rounded too, and with it every test of the three crates runs under Miri, with no
skip.

Out of scope: a canonical solver run under Miri. It belongs to `determinism-matrix`, once a
solver exists.

##### Bare-metal build

CI builds `base` and `kernels` for `x86_64-unknown-none`, a target with no `std`. A dependency or
a `cfg` that pulls in `std` then fails the build, whatever the `no_std` attribute says. Add a CI
job `bare metal`, which the maintainer makes a required check, and a `just` recipe that runs the
same build. Both install the target with `rustup target add` for the pinned toolchain, and
`rust-toolchain.toml` does not list it: listed there, every checkout would download it, and the
Bazel gate's tests that run rustup's cargo in parallel race to install it.

### bans-and-file-rules

Three parts. The first two, bans with planted violations and then workspace rules, were the
tasks `escape-and-float-bans` and `file-tree-rules` before 2026-12-02. Both fire a few times at
most, and both wait for the owner. The third part,
[Ignore reasons in `cfg_attr`](#ignore-reasons-in-cfg_attr), is a small extension of tidy's
`ignore-reason`. A scan on 2026-12-02 found, for the file-tree rules, tabs or trailing
whitespace in two files of `docs/research/`, one executable file (`xtask/agent-token.sh`, which
the list allows), no file over 256 KiB and no file kind outside `.rs`, `.md`, `.toml`, `.yml`,
`.json`, `.lock`, `.fixture`, `.frozen`, `.stderr`, `.txt`, `.sh`, `.gitkeep`, `.gitignore`,
`justfile`, `LICENSE` and `CODEOWNERS`. It runs beside `miri`, which owns every file of
`crates/kernels` but `math.rs`.

#### Escape and float bans

Two parts, both bans in `clippy.toml` with planted violations.

##### Escape hatches

- `clippy.toml`, everywhere: `std::process::exit`, `std::process::abort`, `std::mem::forget`,
  `std::boxed::Box::leak` and `std::thread::spawn`, each with a reason that names what to do
  instead.
- Tidy, nami crates only: the types `Rc`, `Arc`, `Cell`, `RefCell` and `Mutex`. `PATH_BANS`
  matches only the leading path segment, so add a third declarative table that matches an
  identifier anywhere in a path or type, with the same row shape. `macro_rules!` is a new row
  in `MACRO_BANS`, allowed outside `crates/` only.
- `Cell` is allowed in `crates/alloc-guard`, whose counter is a thread-local `Cell` (ADR-0033,
  point 5). Nothing else in the nami crates uses these types today.
- Add the new table to the ratchet's `TABLES` (`xtask/src/ratchet/dialect.rs`), so that the
  ratchet proves its rows only tighten, as it does for the other ban tables.

Tooling keeps `RefCell` in its test doubles; that is why the type bans are scoped.

##### Float selection

Ban `f64::min`, `f64::max`, `f64::clamp`, `f64::minimum`, `f64::maximum` and `f64::is_nan` in
`clippy.toml` (ADR-0033, point 5). Add `kernels::math::min` and `kernels::math::max`, which
assert finite arguments and return the first argument when the two compare equal, so that the
sign of a zero result is fixed. Document that in their doc comments, with a test for `+0.0` and
`-0.0`. Fix any firings, and point the "no silent floors" rule in `TIGER_STYLE.md` at the
wrappers.

Out of scope: `f32`, which nami does not use; if it appears, the same bans apply.

#### File-tree rules

Workspace rules, which read the whole file list. Their code goes in
`xtask/src/tidy/workspace.rs`, a rule path (ADR-20261204-0428, point 4). Each rule there gets a
firing workspace case, a small tree in which it fires, in
`xtask/fixtures/workspace/<id>/<case>.fires.fixture`, also a rule path: the ratchet refuses a
new rule in a rule path without a case (`new_rules_without_cases`).

The file-tree rules in `workspace.rs` only judge the list of files that a walk in the core gives
them: which files are checked is the walk's decision, and the walk and its skip list stay in
`xtask/src/tidy.rs`, beside `files_below` (ADR-20261204-0428, points 4 and 5). A case is written
into a scratch directory with no `.git`, so this walk reads the filesystem, not git's list. It
covers every file below the root, `docs/` and `.claude/` included, which the walk for the
source rules skips. It skips only the root's `.git`, `target`, `lints/target` and
`.claude/worktrees` (other checkouts, whose `.git` files a copy of the tree such as
cargo-mutants' drops), nested checkouts (a directory below the root that holds a `.git`), and
`xtask/fixtures`, whose files hold deliberate violations. A `target` anywhere else is read, as
the source walk reads it (ADR-20261202-1021, point 6).

A case holds only paths and text, with `\n` line ends and a final newline. So:

- `executable` cannot have a case, since a case sets no file mode: its code stays in the core,
  in `xtask/src/tidy.rs`, with its unit test there;
- `file-size` would need a case over 256 KiB in the repository: it stays in the core too;
- `text-bytes` gets a case with a tab and one with trailing whitespace; its carriage-return and
  final-newline parts rest on its unit tests, as `rules-doc`'s dangling link does in the ADR.

Each rule is called from `check_tree` in `xtask/src/tidy.rs`, which stays core, so this part
still waits for the owner (ADR-20261204-0428, point 5).

##### Repository hygiene

Rules ported from TigerBeetle's `tidy.zig`, which read file modes, sizes and contents:

- `file-kind`: every file of the walk above has an extension on an allow-list, or a name on a list
  (`justfile`, `LICENSE`, `CODEOWNERS`; never `.git-blame-ignore-revs`, ADR-20261202-0710);
- `executable`: only files on a list have the executable bit;
- `text-bytes`: no tab, no carriage return and no trailing whitespace in a text file, and a
  final newline;
- `file-size`: no tracked file over 256 KiB, unless listed.

##### Orphan modules

Tidy rule `orphan-module`: every `.rs` file under `crates/`, `xtask/` and `lints/` is reached
from a crate root through `mod` items, or is itself a root that Cargo finds (`src/main.rs`,
`src/bin/`, `tests/`, `benches/`, `examples/`, `build.rs`), or is a fixture. Rust silently
ignores any other file, so its tests never run and its code is never checked.

#### Ignore reasons in `cfg_attr`

Tidy's `ignore-reason` reports an `ignore` without a reason inside a `cfg_attr`, at any depth,
as it reports a bare `#[ignore]` (ADR-20261202-1021, point 5). Its acceptance test
`ignore_reason_rule_fires_in_conditional_attributes` (not `.._in_cfg_attr`, which the
`abbreviation` rule rejects) covers a nested `cfg_attr`. Today it matches only a bare `ignore`
path. This task does it because it already owns `xtask/src/tidy/rust_source.rs`, where
the rule lives; `test-integrity` runs beside `literal-and-cfg-forms`, which owns the same file.
If `miri` lands first, its skips each carry a reason, as its section requires, so the rule has
nothing to report there. A firing there would be one that the scan missed, in files this task
does not own, and is handled as the note after the table says.

### rustdoc-gate

Two parts, in this order: what a file cites exists (the task `citations-exist` before 2026-12-02),
then the crate headers and rustdoc with warnings denied. Both are checks of the documentation and
the crate roots across the whole tree: the first that what a file cites exists, the second that
each crate root has its fixed header and that rustdoc, broken intra-doc links included, warns
about nothing. Both wait for the owner. Since 2026-12-05 it waits for M0's `m0-restart` and
`m0-wire-references`, and since 2026-12-07 for guardrails' `alloc-after-init`, and through it
`determinism-hash` and M0's `m0-style-guide` (see Order), so it checks, and fixes, all of M0's
code. It also waits for `determinism-matrix`, for the outputs plan's `ndf-crate`,
`test-binaries`, `ndf-container` and `outputs-checkpoint`, and for the viewer plan's
`viewer-headless` and `viewer-shell`, so it checks, and fixes, `crates/ndf`, the solver's outputs
and the viewer's apps too; it owns the apps' `src` and `tests` directories for that, as it owns
taskui's. Since 2026-12-22 (Dave's decision: this task is done now) it no longer waits for
`m1-example`, `outputs-cast` or `profile-view`: they come after it, and their PRs meet its
checks.

#### Citations exist

Two rules that check that what a file cites exists. Agents invent citations, and this codebase
cites constantly.

##### Cross-references

Tidy rule `cross-ref`: every reference in a Rust comment, a Markdown file or an error-message
string names something that exists:

- `ADR-NNNN` or `ADR-YYYYMMDD-HHMM`: a file in `docs/design/` or `docs/decisions/` (tidy's
  `adr-reference` checks this one already, in every file, ADR-20261128-1856);
- a repository path in backticks or a link: an existing file or directory;
- `TIGER_STYLE.md, <Section>`: a heading of the style guide;
- `error[<id>]` and `tidy rule <id>`: a registered rule;
- `cargo xtask <command>`: a command that `xtask/src/main.rs` dispatches.

References inside `docs/research/` and to other repositories are exempt.

##### Expect reasons

Tidy rule `expect-cites-record`, in its existing walk over `#[expect]`: a `reason` contains an
ADR ID (`ADR-NNNN` or `ADR-YYYYMMDD-HHMM`) or `#<n>`, and the ADR exists (ADR-0033, point 9). Fix
the existing attributes.

#### Crate headers and rustdoc

Two parts: the crate headers and the rule that checks them, then rustdoc with warnings denied,
which adds the doctest attribute to those headers.

##### Crate headers

Tidy rule `crate-header` (ADR-0033, point 1). Every nami crate root (`crates/*/src/lib.rs`, and
`main.rs` where there is one) starts with the inner attributes fixed for its kind, in a fixed
order, after the crate doc comment:

- `base`, `kernels`: `#![cfg_attr(not(test), no_std)]`, then the nami-only lints;
- every other nami crate, `alloc-guard` included: the nami-only lints. `GlobalAlloc` and
  `Layout` come from `core::alloc`; `std::alloc::System` has no `core` counterpart, so the lint
  does not report it.

The nami-only lints are `#![warn(clippy::print_stdout, clippy::print_stderr,
clippy::std_instead_of_core, clippy::std_instead_of_alloc)]`. `extern crate alloc` anywhere in
`base` or `kernels` is a finding. Write the headers inside the rule's function, not as a new
constant. Fix the 4 `std_instead_of_core` firings in `alloc-guard`.

`TIGER_STYLE.md`'s `no_std` rule rests on `[compiler]` alone today, although nothing stops an
agent deleting the attribute. `retag-style-guide` adds this rule's tag.

##### Rustdoc

The Bazel gate runs rustdoc on every workspace package with `--document-private-items` and
`-D warnings`: what `cargo doc --workspace --no-deps --document-private-items` documents with
`RUSTDOCFLAGS="-D warnings"`, so each library, and each binary whose crate name is not its
library's. It is a Bazel target under `//...` (ADR-20261217-0159, point 4.1), so
`bazel/check.sh` and `bazel/check-full.sh` both run it, and it has no `just` recipe and no cargo
form (point 2 there): a CI run on the cargo path, while that path exists, does not check it. rules_rust's `rust_doc` in `cargo_package` (`bazel/cargo_package.bzl`),
which every package calls, is the likely form: a new package then has the check without an edit.
It must read the workspace lint table, so that the lints below reach it.

The workspace lint table gains `rustdoc::missing_crate_level_docs`,
`rustdoc::unescaped_backticks` and `rustdoc::private_doc_tests`. Every nami crate's header gains
`#![doc(test(attr(deny(warnings))))]`, which `crate-header` requires, so that a doctest that
compiles with warnings fails. Fix every firing, and silence none: no lint level is lowered, and
no package is left out.

`ci_gate_runs_rustdoc_with_warnings_denied` checks the whole path: CI's Bazel gate job runs
`bazel/check-full.sh`, whose `check` part builds `//...`, and every package gets the rustdoc
target with both flags. It fails if any of these goes. `xtask/BUILD.bazel` gives the test the
Bazel files it reads.

### markdown-title

Tidy rule `markdown-title`, in `docs.rs`: a Markdown document has exactly one H1, on its first
line. Lines inside fenced code blocks are not headings. Fixtures that are Markdown carry their
`<!-- path: .. -->` line first, so the rule reads the H1 after it.

It applies to the Markdown files under `docs/` and at the root, but not to:

- files that start with YAML frontmatter (the agents and skills under `.claude/`);
- GitHub templates under `.github/`;
- `CLAUDE.md`, which only includes `AGENTS.md`.

With code blocks skipped, it fires nowhere today.

### retag-style-guide

One PR to the core: tag in `docs/TIGER_STYLE.md` every rule of this plan that a tidy rule or a
dylint lint now checks and that its task did not tag (`crate-header`, `qualifier-last`,
`abbreviation`, `callbacks-last`, `kernel-shape`, `assertion-shape`, `float-literal-form`,
`target-cfg`, `comment-sentence`, `comment-history`, `markdown-title`, `nami_same_type_params`,
`nami_test_gate_in_body`, `nami_constant_eq`), replacing `[review]` where the check covers the
whole rule. Add a style-guide test that names each of these rules and requires its tag. If #77
has moved the tags into the registry by then, tag the rows there instead, and the PR may merge
on the ratchet.

### review-tag-ratchet

Tidy rule `review-ratchet`: the number of `[review]` tags in `docs/TIGER_STYLE.md` is at most the
number written in the rule's function, after `retag-style-guide` has lowered it. A PR that
mechanises a rule lowers the number. A PR that adds a review-only rule has to raise it, which is
an edit of the rule, so the code owner sees it.

### determinism-matrix

Widen guardrails task `determinism-hash` once it exists. The canonical problem set gives the same
output hash for:

- `target-cpu=x86-64` and `target-cpu=x86-64-v3`, where FMA contraction would show;
- the `dev` and `release` profiles;
- x86-64 and aarch64 runners;
- a run under Miri with float non-determinism randomised, on the smallest canonical problem.

A mismatch fails the post-merge job, and the job names the pair that differs.
