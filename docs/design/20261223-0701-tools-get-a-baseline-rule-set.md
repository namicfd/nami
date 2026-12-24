# ADR-20261223-0701: The full rule set is for `crates/` and `apps/`, and the tools get a baseline

- Date: 2026-12-23
- Deciders: maintainer
- Amends: ADR-0001 and ADR-0013 (Context and Alternatives, `extern-crate-std`), ADR-0020
  (Consequences, "The doc-tag check (ADR-0018) covers part of this"), ADR-20261201-1517 (point 3,
  what a foreign gate skips), ADR-20261202-0710 (Enforcement, the planned `file-kind`), ADR-0004
  (Enforcement, a function of more than 10 lines without an assertion), ADR-0019 (point 5, the edit
  hook reads `TIGER_STYLE.md`), ADR-20261203-0900 (point 1, the members that dylint leaves out),
  ADR-20261201-2115 (point 1, an app has the rules of `xtask`), ADR-20261217-1026 (Known gaps) and
  ADR-20261209-2357 (Context; the registry's `determinism-hash` row, whose gaps are now in the
  module doc of `xtask/src/determinism.rs`), ADR-0033 (point 1, one lint level for every crate;
  point 2, for the tools; point 3, the forbidden abbreviations; point 10, `float-literal-form`,
  `file-kind`, `text-bytes`, `file-size`, `orphan-module` for the tools, and the two dylint lints),
  ADR-0018 (point 4, tidy checks the tags; point 5, tidy ties a planned mechanism to its task; point
  8, the rules that a foreign tree skips; Enforcement; Known gaps, the registry row of clippy's
  fixture test), ADR-0006 (Decision: tidy's 70 physical lines, 100 columns, bounded loops outside
  the product and `#[ignore]` without a reason; Known gaps, `float-eq-in-eq-fn`), ADR-0003
  (Enforcement: `extern-crate-std`), ADR-20261204-1501 (point 3, "`clippy.toml` configures no
  `disallowed-names`"; point 4), ADR-20261202-2241 (Known gap, the rule `abbreviation`),
  ADR-20261202-1021 (point 5: clippy's `ignore_without_reason` in place of tidy's `ignore-reason`,
  and no reason asked of an `ignore` in a `cfg_attr` whose predicate no checked build meets, but
  Miri's), ADR-20261202-2045 (Enforcement: `lint-library-order`), ADR-20261204-0428 (the
  `planned-task` case), ADR-20261217-0827 (`extern-crate-std`), ADR-20261222-1448 (Known gap, the
  passing case of `doc-tag`), ADR-20261222-1459 (point 6: tidy's `comment-history` no longer
  rejects `round <n>`)
- Summary: Supersedes ADR-20261217-0631. `crates/` and `apps/` keep the full rule set. The tools
  (`xtask`, `agent-token`, `task-model`, `lints`) get a baseline: rustfmt, compiler warnings,
  clippy's pedantic group with a few lints and the bans of `clippy.toml`, and the tidy rules that
  apply everywhere. 26 tidy rules and 3 dylint lints that caught little in the product, or that a
  stock tool covers, are gone.
- Changed: 2026-12-24, #1229, ruled by the maintainer: Consequences, a test holds seven tags of tidy
  rules and dylint lints to the tooling

## Context

The maintainer ruled on 2026-12-22, in a work order that simplifies the project's tooling: rules
follow the same line as mutation testing. "`crates/` and `apps/` get the full set, and the tools
get a baseline." The work order takes its list of rules from a report on what each rule had caught,
and changes it in three places: `apps/` gets the full set, `workflow-key-job` and the
`expect-budget` rules stay, and of the dylint lints only those that the report names go.

- **The rules mostly judged the tools that hold them.** The report counted the fires in about 4,000
  agent transcripts: 82% of the fires of clippy, dylint and rustc, and 74% of tidy's on Rust files,
  were on the tools. Nine pull requests that only changed style touched about 19,000 lines in the
  tools and 599 in `crates/`.
- **Some rules needed large readers for cases that nami does not have.** A Markdown reader, of about
  2,080 lines by the report's count, found the doctests that two rules judged, and the tree has no
  doctest that compiles. The naming rules followed names through `macro_rules!` calls, which
  `crates/` may not contain.
- **Some repeat a stock tool.** rustfmt reports a line over 100 columns, and clippy a long function
  and an `#[ignore]` without a reason.

A solver that gives a plausible wrong answer is what nami fears most (`TIGER_STYLE.md`). The tools
compute no result, and their mistakes show as a failing check.

## Decision

1. **The product is `crates/` and `apps/`. Everything else is a tool.** The product keeps the
   workspace lint table, every dylint lint that remains and every tidy rule that remains. No
   remaining rule that read only `crates/` changes, but `target-cfg` (point 4).
2. **The tools' baseline** is rustfmt, compiler warnings as errors, and a `[lints]` table in each
   tool's own manifest: `clippy::pedantic`, `unwrap_used`, `todo`, `dbg_macro`, `allow_attributes`,
   `allow_attributes_without_reason` and the `disallowed_*` lints with today's `clippy.toml`. All
   but `lints`, on whose code the gate runs no rustdoc, also have the three rustdoc lints of the
   workspace table. The two `allow_attributes` lints are there because an `#[allow]` would otherwise
   escape `expect-budget`, which the maintainer keeps. `lints` also allows `no_mangle_with_rust_abi`
   and `option_option`, for the entry points that dylint prescribes and for two helpers of
   `nami_recursion`. dylint does not run on the tools.
3. **These tidy rules read the product only:** `unbounded-loop`, `test-goal`, `assertion-shape` and
   `orphan-module`. Every other rule that read the tools still does: they cost the tools nothing
   today.
4. **Two rules read less:**
   - `target-cfg` no longer reads doctests, since its reader is gone;
   - `comment-history` reports `#<n>` only, not `round <n>`, and knows only fences of three
     backticks.
5. **These rules and lints are gone.** The Evidence says what each has caught.

   | Rule or lint | What holds the rule now |
   |---|---|
   | `line-length` | rustfmt's `error_on_line_overflow` and `error_on_unformatted` |
   | `function-length` | `clippy::too_many_lines`, 60 lines of code |
   | `ignore-reason` | `clippy::ignore_without_reason`, in the pedantic group, for a bare `#[ignore]` and for one in a `cfg_attr` whose predicate holds in the build that clippy checks; `test-integrity` for `cfg_attr(miri, ignore)`; review for the reason of an `ignore` under any other predicate; in the product, adding one to an existing test still needs the `changes-tests` label, and on a new test only review sees it |
   | `extern-crate-std` | the build of `base` and `kernels` for a target without `std` |
   | `abbreviation` | `clippy::disallowed_names`, for the whole names of local bindings and parameters outside `#[test]` functions and `#[cfg(test)]` modules, but `buf`, `dst` and `ptr`, which traits choose, held by the test `abbreviations_fire`; review for the rest |
   | `unasserted-function` | `assertion-density`, on a crate's average |
   | `doc-attribute-value` | nothing: it served the doctest reader |
   | `taskui-doc-example` | the test `taskui_has_no_doc_example` in `xtask/tests/bazel_hermetic.rs` |
   | `doc-tag`, `doc-tool-name`, `planned-task` | review |
   | `qualifier-last`, `callbacks-last`, `callbacks-last-imported` | review |
   | `comment-sentence`, `float-literal-form`, `float-eq-in-eq-fn`, `kernel-float-alias` | review |
   | `host-program`, `shell-host-program`, `kill-program` | review; a Bazel test's `PATH` holds only what `bazel/hermetic.sh` puts there |
   | `file-kind`, `file-size`, `text-bytes` | review |
   | `lint-library-order`, `workflow-event` | review |
   | `nami_constant_eq`, `nami_test_gate_in_body`, `nami_generated_indirection` | review |

   Gone with them are the test that held the style guide's examples to the gate
   (`xtask/tests/style_guide_examples.rs`), the step that ran clippy on the lints' UI cases (`cargo
   xtask ui-clippy`), and the registry's table `BUILT`.
6. **Kept, although the report would drop or replace them:**
   - `workflow-key-job`, `expect-budget`, `expect-listed`, `gamma-reason`, `gamma-variable` and
     `document-suppression`: the maintainer's ruling;
   - `xtask/tests/clippy_fixtures.rs`, which plants a violation for each lint of the workspace
     table's `rust` and `clippy` parts and each path and name that `clippy.toml` bans: clippy's own
     warning does not replace it. For a path that does not resolve, or a lint it does not know,
     clippy at most warns, and says nothing for `f64::max`. `-D warnings` makes no error of it, and
     the gate passes with the ban off;
   - `assertion-shape`: its replacement, `clippy::manual_assert_eq`, is silent when the assertion
     has a message, and every nami assertion has one;
   - `orphan-module` for the product, by the maintainer's ruling of 2026-12-23 on #1149: Rust
     ignores a file that no `mod` reaches without a word, and `cargo xtask test-integrity` still
     counts its tests, so nothing else would see that `mod tests;` was removed;
   - the part of `unbounded-loop` that reads `for`: `nami_unbounded_for` does not run on `taskui`
     and `viewer`;
   - `unbounded-parse` and the bound on nesting: the ratchet's proof parses through them;
   - `runtime-dependency`, `dependency-override`, `cargo-feature`, `cargo-target-table`,
     `cargo-config-override` and `build-file-form`: neither `cargo metadata` nor `Cargo.lock` shows
     a `[source]` table that replaces crates.io, and the full `cargo metadata` needs a registry,
     which a hermetic test does not have. So the TOML reader would stay either way;
   - `executable`: ADR-20261222-1448 gave its list an owner;
   - `cargo-locked` and `bazel-lockfile-fresh`: the report ties them to a later step;
   - `nami_recursion`, `kernel-indirection` and `compile-time-path` as they are: a shorter form
     would weaken a rule that stays;
   - the registry's table `PLANNED`: the ratchet refuses a registry without it.
7. **The cuts.** A code owner approves them on the exact head (ADR-20261222-1448, point 2).

```ratchet-cuts
lint nami_constant_eq: removed
lint nami_generated_indirection: removed
lint nami_test_gate_in_body: removed
tidy rule abbreviation: removed
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at lints/src/snapshot.rs, line 15
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at lints/src/snapshot.rs, line 5
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at lints/src/snapshot.rs, line 7
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at lints/src/snapshot.rs, line 8
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at task-model/src/snapshot.rs, line 15
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at task-model/src/snapshot.rs, line 5
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at task-model/src/snapshot.rs, line 7
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at task-model/src/snapshot.rs, line 8
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at xtask/src/snapshot.rs, line 15
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at xtask/src/snapshot.rs, line 5
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at xtask/src/snapshot.rs, line 7
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at xtask/src/snapshot.rs, line 8
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at xtask/tests/snapshot.rs, line 15
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at xtask/tests/snapshot.rs, line 5
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at xtask/tests/snapshot.rs, line 7
tidy rule assertion-shape: not in the snapshot of the fires case of assertion-shape at xtask/tests/snapshot.rs, line 8
tidy rule assertion-shape: not reported by `tidy --root` on xtask/fixtures/tidy/assertion-shape.fires.fixture:15
tidy rule assertion-shape: not reported by `tidy --root` on xtask/fixtures/tidy/assertion-shape.fires.fixture:5
tidy rule assertion-shape: not reported by `tidy --root` on xtask/fixtures/tidy/assertion-shape.fires.fixture:7
tidy rule assertion-shape: not reported by `tidy --root` on xtask/fixtures/tidy/assertion-shape.fires.fixture:8
tidy rule assertion-shape: not reported on xtask/fixtures/tidy/assertion-shape.fires.fixture:15
tidy rule assertion-shape: not reported on xtask/fixtures/tidy/assertion-shape.fires.fixture:5
tidy rule assertion-shape: not reported on xtask/fixtures/tidy/assertion-shape.fires.fixture:7
tidy rule assertion-shape: not reported on xtask/fixtures/tidy/assertion-shape.fires.fixture:8
tidy rule callbacks-last-imported: removed
tidy rule callbacks-last: removed
tidy rule comment-history: not in the snapshot of the fires case of comment-history at crates/alloc-guard/src/snapshot.rs, line 4
tidy rule comment-history: not in the snapshot of the fires case of comment-history at crates/alloc-guard/tests/snapshot.rs, line 4
tidy rule comment-history: not in the snapshot of the fires case of comment-history at crates/base/src/snapshot.rs, line 4
tidy rule comment-history: not in the snapshot of the fires case of comment-history at crates/kernels/src/snapshot.rs, line 4
tidy rule comment-history: not in the snapshot of the fires case of comment-history at crates/kernels/tests/snapshot.rs, line 4
tidy rule comment-history: not in the snapshot of the fires case of comment-history at crates/reference/src/snapshot.rs, line 4
tidy rule comment-history: not in the snapshot of the fires case of comment-history at crates/solver/src/snapshot.rs, line 4
tidy rule comment-history: not in the snapshot of the fires case of comment-history at home, line 4
tidy rule comment-history: not in the snapshot of the fires case of comment-history at lints/src/snapshot.rs, line 4
tidy rule comment-history: not in the snapshot of the fires case of comment-history at task-model/src/snapshot.rs, line 4
tidy rule comment-history: not in the snapshot of the fires case of comment-history at xtask/src/snapshot.rs, line 4
tidy rule comment-history: not in the snapshot of the fires case of comment-history at xtask/tests/snapshot.rs, line 4
tidy rule comment-history: not reported by `tidy --root` on xtask/fixtures/tidy/comment-history.fires.fixture:5
tidy rule comment-history: not reported on xtask/fixtures/tidy/comment-history.fires.fixture:5
tidy rule comment-sentence: removed
tidy rule doc-attribute-value: removed
tidy rule doc-tag: removed
tidy rule doc-tool-name: removed
tidy rule extern-crate-std: removed
tidy rule file-kind: removed
tidy rule file-size: removed
tidy rule float-eq-in-eq-fn: removed
tidy rule float-literal-form: removed
tidy rule function-length: removed
tidy rule host-program: removed
tidy rule ignore-reason: removed
tidy rule kernel-float-alias: removed
tidy rule kill-program: removed
tidy rule line-length: removed
tidy rule lint-library-order: removed
tidy rule orphan-module: not reported at xtask/src/forgotten.rs:0 of xtask/fixtures/workspace/orphan-module/forgotten.fires.fixture
tidy rule planned-task: removed
tidy rule qualifier-last: removed
tidy rule shell-host-program: removed
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/alloc-guard/src/snapshot.rs, line 20
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/alloc-guard/src/snapshot.rs, line 27
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/alloc-guard/src/snapshot.rs, line 31
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/alloc-guard/tests/snapshot.rs, line 20
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/alloc-guard/tests/snapshot.rs, line 27
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/alloc-guard/tests/snapshot.rs, line 31
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/base/src/snapshot.rs, line 20
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/base/src/snapshot.rs, line 27
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/base/src/snapshot.rs, line 31
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/kernels/src/snapshot.rs, line 20
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/kernels/src/snapshot.rs, line 27
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/kernels/src/snapshot.rs, line 31
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/kernels/tests/snapshot.rs, line 20
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/kernels/tests/snapshot.rs, line 27
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/kernels/tests/snapshot.rs, line 31
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/reference/src/snapshot.rs, line 20
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/reference/src/snapshot.rs, line 27
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/reference/src/snapshot.rs, line 31
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/solver/src/snapshot.rs, line 20
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/solver/src/snapshot.rs, line 27
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at crates/solver/src/snapshot.rs, line 31
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at home, line 20
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at home, line 27
tidy rule target-cfg: not in the snapshot of the fires case of target-cfg at home, line 31
tidy rule target-cfg: not reported by `tidy --root` on xtask/fixtures/tidy/target-cfg.fires.fixture:20
tidy rule target-cfg: not reported by `tidy --root` on xtask/fixtures/tidy/target-cfg.fires.fixture:27
tidy rule target-cfg: not reported by `tidy --root` on xtask/fixtures/tidy/target-cfg.fires.fixture:31
tidy rule target-cfg: not reported on xtask/fixtures/tidy/target-cfg.fires.fixture:20
tidy rule target-cfg: not reported on xtask/fixtures/tidy/target-cfg.fires.fixture:27
tidy rule target-cfg: not reported on xtask/fixtures/tidy/target-cfg.fires.fixture:31
tidy rule taskui-doc-example: removed
tidy rule test-goal: not in the snapshot of the fires case of test-goal at lints/src/snapshot.rs, line 4
tidy rule test-goal: not in the snapshot of the fires case of test-goal at task-model/src/snapshot.rs, line 4
tidy rule test-goal: not in the snapshot of the fires case of test-goal at xtask/src/snapshot.rs, line 4
tidy rule test-goal: not in the snapshot of the fires case of test-goal at xtask/tests/snapshot.rs, line 4
tidy rule test-goal: not reported by `tidy --root` on xtask/fixtures/tidy/test-goal.fires.fixture:4
tidy rule test-goal: not reported on xtask/fixtures/tidy/test-goal.fires.fixture:4
tidy rule text-bytes: removed
tidy rule unasserted-function: removed
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at lints/src/snapshot.rs, line 10
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at lints/src/snapshot.rs, line 14
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at lints/src/snapshot.rs, line 18
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at lints/src/snapshot.rs, line 22
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at lints/src/snapshot.rs, line 26
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at lints/src/snapshot.rs, line 30
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at lints/src/snapshot.rs, line 34
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at lints/src/snapshot.rs, line 38
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at lints/src/snapshot.rs, line 6
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at task-model/src/snapshot.rs, line 10
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at task-model/src/snapshot.rs, line 14
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at task-model/src/snapshot.rs, line 18
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at task-model/src/snapshot.rs, line 22
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at task-model/src/snapshot.rs, line 26
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at task-model/src/snapshot.rs, line 30
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at task-model/src/snapshot.rs, line 34
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at task-model/src/snapshot.rs, line 38
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at task-model/src/snapshot.rs, line 6
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/src/snapshot.rs, line 10
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/src/snapshot.rs, line 14
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/src/snapshot.rs, line 18
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/src/snapshot.rs, line 22
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/src/snapshot.rs, line 26
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/src/snapshot.rs, line 30
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/src/snapshot.rs, line 34
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/src/snapshot.rs, line 38
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/src/snapshot.rs, line 6
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/tests/snapshot.rs, line 10
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/tests/snapshot.rs, line 14
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/tests/snapshot.rs, line 18
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/tests/snapshot.rs, line 22
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/tests/snapshot.rs, line 26
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/tests/snapshot.rs, line 30
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/tests/snapshot.rs, line 34
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/tests/snapshot.rs, line 38
tidy rule unbounded-loop: not in the snapshot of the fires case of unbounded-loop at xtask/tests/snapshot.rs, line 6
tidy rule unbounded-loop: not reported by `tidy --root` on xtask/fixtures/tidy/unbounded-loop.fires.fixture:10
tidy rule unbounded-loop: not reported by `tidy --root` on xtask/fixtures/tidy/unbounded-loop.fires.fixture:14
tidy rule unbounded-loop: not reported by `tidy --root` on xtask/fixtures/tidy/unbounded-loop.fires.fixture:18
tidy rule unbounded-loop: not reported by `tidy --root` on xtask/fixtures/tidy/unbounded-loop.fires.fixture:22
tidy rule unbounded-loop: not reported by `tidy --root` on xtask/fixtures/tidy/unbounded-loop.fires.fixture:26
tidy rule unbounded-loop: not reported by `tidy --root` on xtask/fixtures/tidy/unbounded-loop.fires.fixture:30
tidy rule unbounded-loop: not reported by `tidy --root` on xtask/fixtures/tidy/unbounded-loop.fires.fixture:34
tidy rule unbounded-loop: not reported by `tidy --root` on xtask/fixtures/tidy/unbounded-loop.fires.fixture:38
tidy rule unbounded-loop: not reported by `tidy --root` on xtask/fixtures/tidy/unbounded-loop.fires.fixture:6
tidy rule unbounded-loop: not reported on xtask/fixtures/tidy/unbounded-loop.fires.fixture:10
tidy rule unbounded-loop: not reported on xtask/fixtures/tidy/unbounded-loop.fires.fixture:14
tidy rule unbounded-loop: not reported on xtask/fixtures/tidy/unbounded-loop.fires.fixture:18
tidy rule unbounded-loop: not reported on xtask/fixtures/tidy/unbounded-loop.fires.fixture:22
tidy rule unbounded-loop: not reported on xtask/fixtures/tidy/unbounded-loop.fires.fixture:26
tidy rule unbounded-loop: not reported on xtask/fixtures/tidy/unbounded-loop.fires.fixture:30
tidy rule unbounded-loop: not reported on xtask/fixtures/tidy/unbounded-loop.fires.fixture:34
tidy rule unbounded-loop: not reported on xtask/fixtures/tidy/unbounded-loop.fires.fixture:38
tidy rule unbounded-loop: not reported on xtask/fixtures/tidy/unbounded-loop.fires.fixture:6
tidy rule workflow-event: removed
xtask/src/tidy/rust_source.rs: Visitor::check_body no longer calls self.check_float_equality
xtask/src/tidy/rust_source.rs: Visitor::visit_impl_item_fn no longer calls self.check_body
xtask/src/tidy/rust_source.rs: Visitor::visit_item_fn no longer calls self.check_body
xtask/src/tidy/rust_source.rs: Visitor::visit_trait_item_fn no longer calls self.check_body
xtask/src/tidy/style_guide.rs: check no longer calls check_tool_names
```

## Enforcement

- Points 1 and 2: the manifests. The root's `[workspace.lints]` holds for the crates and apps that
  say `workspace = true`, and each tool's manifest holds its own table. Only the code owner's review
  of every manifest keeps them so. `xtask/src/dylint.rs`, `bazel/check.sh` and `bazel/check-full.sh`
  name what dylint runs on.
- Points 1 and 3: `tidy::is_product`, which the rules of point 3 ask. `unbounded-loop`, `test-goal`
  and `orphan-module` have a test on a path of the product and of a tool, `assertion-shape` has a
  snapshot of both, and `orphan-module` has workspace cases.
- Points 4 to 6: tidy's registry and `lints/src/lib.rs`. The ratchet fails a later change that
  removes or narrows a rule that is left.
- Point 7: the ratchet compares the list with its findings.
- The rule `cross-ref` lets the documents below `docs/` still cite what this ADR removes: six names
  and three paths in the tables of `xtask/src/tidy/docs.rs`.
- That a new rule spares the tools has no check: `docs/playbooks/add-a-guardrail.md` asks for it.

## Consequences

- A change to a tool passes the gate with fewer rounds. The code of the rules and lints, with their
  cases, is about 41% shorter: about 33,700 lines, from about 57,600.
- **The style guide's tags are prose,** but for `[clippy:..]` and `[rustc:..]`, which
  `clippy_fixtures.rs` holds to the lint table, and for the tags of six tidy rules and one dylint
  lint: the test `strict_rust_rules_are_tagged` in `xtask/src/tidy/registry.rs` lists these seven
  checks, and requires that each exists and that the guide tags a rule with it. Nothing checks that
  any other tag names a mechanism that exists. A pull request that removes a check removes its tags.
- **In the tools, a test file that no `mod` reaches runs no test, and no check says so.** Rust
  ignores the file without a word. `cargo xtask test-integrity` still counts its tests, so it does
  not see that `mod tests;` was removed.
- **`kernel-shape` no longer sees a float output behind an alias that another file declares, and
  only review does.** It reads one file, and `kernel-float-alias` kept such aliases inside one.
  With `pub type Cells = [f64];` in one kernel module, a function in another that takes
  `&mut Cells` passes without the `all_finite` backstop (ADR-0004). Outside tests,
  `crates/kernels` declares no such alias today.
- **A function may be longer than 70 physical lines.** The limit is 60 lines of code in its body,
  and no check counts its blank lines and comments.
- **An abbreviation passes the checks** inside a longer name, such as `cell_idx`; as the name of a
  field, a function, a constant, a type, a variant or a module; and anywhere in a `#[test]` function
  or a `#[cfg(test)]` module.
- **A skip under a predicate that is false where clippy runs needs no reason,** but for Miri's. The
  gate on Linux passes `#[cfg_attr(target_os = "macos", ignore)]`, and every gate passes
  `#[cfg_attr(not(debug_assertions), ignore)]`.
- **A `dyn` or function pointer that a macro writes** is not reported. `nami_recursion` does not
  follow a call through one, so a cycle there is a gap again. On 2026-12-17 the libraries of the
  crates and of `task-model` held six, all from core's `#[derive(Debug)]`.
- **The tools may recurse,** and only review sees it. Tidy still bounds how deep a file nests before
  a parser recurses over it.

## Alternatives considered

- **Keep one lint level for every crate** (ADR-0033, point 1). It rejected a looser tier for `xtask`
  because agents copy what they find. A month of transcripts shows the price: most of the fires, and
  most of the lines changed for style, were in the tools.
- **Give `apps/` the baseline too,** as the report proposed. Declined by the maintainer: the apps
  are what users see.
- **Drop dylint.** Declined by the maintainer. `nami_float_reduction`, `nami_recursion`,
  `nami_same_type_params`, `nami_unbounded_for` and `nami_underscore_must_use` stay.
- **Drop the tidy rules that still read the tools,** such as `direct-libm`. Not done: they need no
  work in the tools, and each would be one more cut.

## Evidence

- The maintainer's rulings 1 to 3 of 2026-12-22, and line 5 of their work order.
- **What each dropped rule caught.** A recount on 2026-12-23 over 4,214 agent transcripts. A fire is
  one transcript in which the rule reported a file that git has; the product's share is in the
  second column. It is a lower bound, because agents often cut output short, and it may include
  violations that someone planted. A lint's fires are looser: the transcript names the lint next to
  the file.

  | Rule or lint | Fires | In the product |
  |---|---|---|
  | `line-length` | 91 | 1 |
  | `comment-sentence` | 45 | 29 |
  | `unasserted-function` | 33 | 33 |
  | `abbreviation` | 23 | 10 |
  | `function-length` | 16 | 1 |
  | `file-size` | 14 | 0 |
  | `qualifier-last` | 13 | 13 |
  | `float-literal-form` | 7 | 6 |
  | `doc-tool-name` | 6 | 0 |
  | `callbacks-last` | 5 | 1 |
  | `lint-library-order` | 2 | 0 |
  | `nami_generated_indirection` | 2 | 0 |
  | `host-program` | 1 | 0 |
  | `text-bytes` | 1 | 0 |
  | `workflow-event` | 1 | 0 |
  | `nami_constant_eq` | 1 | 0 |
  | `nami_test_gate_in_body` | 1 | 0 |
  | `doc-tag`, `file-kind`, `float-eq-in-eq-fn`, `kill-program`, `planned-task` | 0: only on files that git does not have, such as a test's own | 0 |
  | `callbacks-last-imported`, `doc-attribute-value`, `extern-crate-std`, `ignore-reason`, `kernel-float-alias`, `shell-host-program`, `taskui-doc-example` | never fired | 0 |

- **`unasserted-function` and `qualifier-last` fired on the product only, and made it worse in
  places.** The first made an error type's `Display::fmt` assert while it formats an error
  (`crates/mesh/src/pool.rs`), and the second, by the report's account, turned `total_variation`,
  the term of the literature, into `variation_total`.
- **Trials on 2026-12-23,** with the pinned tools: `ignore_without_reason` fires on a bare
  `#[ignore]`; `disallowed_names` fires on `tmp`; a ban whose path does not resolve, and an unknown
  lint in a lint table, give at most a warning (none for `f64::maxx`) and exit 0 under
  `-D warnings`; `manual_assert_eq` fires without a message and not with one; rustfmt reports a
  comment and a string over 100 columns.
