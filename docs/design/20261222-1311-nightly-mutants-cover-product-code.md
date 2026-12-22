# ADR-20261222-1311: The nightly mutates product code only, all of it every night

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-0009 (Post-merge checks: "full mutation testing" is of product code only);
  ADR-20261204-1926 (point 5, the lint library; point 6, the rotation; point 9, the
  tests left out; point 8, the state of `lints/target/`; point 10, `--exclude-file
  xtask/src/main.rs` and the directives in the tools);
  ADR-20261202-1025 (point 1, the rotation; point 2, the shards a night; point 3, the night
  in a shard's report; point 5, the dispatch of one night); ADR-20261208-0623 (points 1, 2, 3
  and 5, how shards are sized and counted; point 6, the estimate for GitHub's runners);
  ADR-20261204-2002 (point 5, the nightly as evidence for `xtask`'s rule code)
- Summary: The nightly `mutants (full)` mutates `crates/` and `apps/` only, every mutant every
  night, in as many shards as their count needs, four today. The project's own tools (`xtask`,
  `agent-token`, `task-model` and `lints`) are not mutated and hold no `gamma::skip` directives.

## Context

The maintainer ruled on 2026-12-22, through their supervisor session, in a work order that
simplifies the project's tooling: "Mutation testing covers `crates/` and `apps/` only. The repo's
own tools (`xtask`, `agent-token`, `task-model`, `lints`) leave the nightly." If all remaining
mutants fit in one night, they are tested every night and the rotation goes.

- **Most mutants were in the tools.** At `dc86a2b`, `cargo gamma list mutants` names 42,429
  unsuppressed mutants in the nightly's two workspaces. 5,537 of them, 13%, are in `crates/` and
  `apps/`.
- **The tools' tests stopped shards that held product mutants.** gamma runs the tests of each
  package that has mutants in the shard before it tests any mutant, and nearly every shard held
  mutants of `xtask`. On 2026-12-22 a test of `xtask` that reads `.cargo/config.toml` failed in
  gamma's copy of the checkout, and all 11 workspace shards were red (#1053). On 2026-12-20 and
  2026-12-21 another `xtask` test stopped one shard each.
- **The rotation existed because of that size.** One seventh of the mutants a night meant that a
  survivor in a numerical kernel could take a week to show.

## Decision

1. **The nightly mutates `crates/` and `apps/` only.** `cargo gamma run` selects the root
   workspace's files by `--file 'crates/**' --file 'apps/**'`, so a new crate or app is covered
   without a change to the workflow. `xtask`, `xtask/agent-token`, `task-model` and `lints` are not
   mutated.
2. **Every mutant, every night.** The rotation, its `night` input and the cap on shards a night are
   gone. `mutants (full) shards` still lists the mutants; it now splits all of them into the fewest
   shards with a mean of `PER_SHARD` mutants or fewer, 1,400, which gives four shards today. At
   most four run at once, as before.
3. **A shard that runs out of time is answered by a lower `PER_SHARD`.** Up to 60% of the step's
   185 minutes for a shard stays the aim (ADR-20261208-0623, point 1).
4. **The tools hold no `gamma::skip` directives.** Their 82 directives are removed and
   `xtask/expect-budget.txt` falls from 118 to 36. The directives in `crates/` stay, and the rules
   on them (ADR-20261204-1926, point 10; ADR-20261215-1734; ADR-20261217-1032) are unchanged.
5. **No test is left out of the run.** `clippy_fixtures` and `style_guide_examples` were excluded by
   name; they are tests of `xtask`, which the run no longer starts.

What stays: all of gamma's mutators, whole test binaries, libtest, cold starts, the two gates that
fail a shard on any undetected mutant, the progress lines, the reports, and the runner variable.

## Enforcement

- The selection, `PER_SHARD` and the limits are in `.github/workflows/post-merge.yml`, which is
  code-owned. gamma fails on a `--file` pattern that matches no file, so a renamed directory does
  not pass as an empty run.
- `a_macos_gate_dispatch_runs_no_nightly_job` in `xtask/tests/workflows.rs` pins, unchanged, the
  jobs of `post-merge` and that the shards run only on the schedule or a dispatch of `all`.
- `expect-budget` and `expect-listed` (tidy) hold the budget to the directives in the tree, so a
  directive that comes back in a tool needs a raise. Nothing else refuses one there.

## Consequences

- A survivor in product code shows the night after its merge, not within seven nights.
- **Weak tests of the tools go unnoticed by mutation.** Their own tests, the fixtures and UI cases,
  and the ratchet's proof on rule paths (ADR-0022), which this ADR does not change, are what is
  left. An agent may still run `cargo gamma run` on a tool locally; equivalent mutants then show as
  survivors, since their directives are gone.
- `NAMI_UNMUTATED_ROOT` and `tidy::unmutated` serve such local runs only. CI no longer sets the
  variable: no test in `crates/` or `apps/` reads it.
- #1053's test still fails in gamma's copy if someone mutates `xtask` locally.
- The nightly stays red while product code has survivors, as before. The four nights measured below
  reported 267 of them, in 42 of the rotation's 77 shards.

## Alternatives considered

- **Keep the rotation on the smaller set.** Rejected: the whole set fits in one night, so a
  rotation would only delay its results.
- **A fixed matrix of four shards, without the listing job.** Rejected: the shards' job would then
  carry the schedule's `if:` itself, and `mutation_jobs_install_software_vulkan` refuses a job-level
  `if:` on a job that tests mutants, so that none is skipped unseen. The listing also adds a shard
  by itself as the product code grows.
- **Exclude the tools by name (`--exclude-file 'xtask/**'` and so on).** Rejected: a new tool would
  join the run unasked.
- **Fix #1053's test and keep mutating the tools.** Rejected by the ruling.

## Evidence

- **Mutants listed at `dc86a2b`,** unsuppressed, with cargo-gamma 0.8.0: `xtask` 33,701,
  `lints` 1,388, `agent-token` 946, `task-model` 857; `reference` 1,946, `solver` 1,886,
  `kernels` 688, `ndf` 583, `taskui` 171, `mesh` 156, `base` 83, `alloc-guard` 24. In four shards
  the product's 5,537 split into 1,418, 1,369, 1,408 and 1,342.
- **Time, from the JSON reports of the nights of 2026-12-18 to 2026-12-21** (all on `3722025`, home
  runner, `--jobs 2`): the four nights ran 44 of the rotation's 77 shards, 42 finished, and the
  2,518 product mutants in those took 11,512 s of test time. Scaled by 77/42 that is 21,105 s, or 176 minutes at two at a time, for about 4,600
  mutants. `solver` takes 94% of it, nearly all in 123 survivors of about 84 s each; a killed
  mutant takes 0.01 to 1 s on average, by crate.
- **Estimate for one night:** 176 minutes scaled by the count to today's 5,537 mutants is about
  210. Over four shards that is 53 minutes each, plus the 20 that ADR-20261208-0623 allows for the
  cold build and the baseline, and some spread between shards: about 80 of the step's 185 minutes
  on a 5-vCPU home runner. On GitHub's 4-vCPU runners, the fallback, that is about 100 minutes,
  scaled by 5/4 as in ADR-20261208-0623, point 6, and not measured.
  `ndf`, which is newer than those reports, has no measured time. No full shard of this selection
  has run yet; the first night measures it.
