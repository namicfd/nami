# ADR-20261204-1305: The nightly mutation run keeps an outcome store that only `main` writes

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-20261202-1025 (Full mutation testing rotates over seven nights: points 1, 2, 3
  and 5, and the alternative "one long job a night, resuming where the last stopped");
  ADR-20261204-1241 (its consequence that the store of #404 extends `ratchet::reuse::Key`:
  the store has a key of its own per mutant, point 1)
- Summary: `mutants (full)` keys each mutant on its function's text, its mutation and the
  environment, and keeps the last outcome of each key in a store in `main`'s Actions cache.
  Each night tests the stored outcomes about to go stale, the mutants whose key the store
  lacks, and more of the oldest stored outcomes up to a seventh, and reports on every mutant.
  Only the nightly run on `main` saves the store, from its own shards' outcomes, so no pull
  request can write an outcome into it.

## Context

`mutants (full)` tests the workspace's mutants, about 5,700 with this change, nearly all in
`xtask`. ADR-20261202-1025 split them into fixed slices and tested a seventh of them each
night. That bounds the night, but a mutant in code that merged today waits up to seven nights,
each night's report covers only its own seventh, and every night retests slices in which
nothing changed. Most of a night's mutants are unchanged since the night before: on three
days measured on 2026-12-04, 96%, 46% and 83% of the mutants were in functions whose text had
not changed (issue #403, research notes).

cargo-mutants 27.1 has no store of its own. `--iterate` skips the names that a local
`mutants.out` lists as caught or unviable, which is keyed on names (with line numbers) and needs the
previous output directory. A store needs a key that survives unrelated edits, a place to live
between runs, and a rule for who may write it: an outcome in the store is evidence that the
nightly report states without testing again, so a wrong outcome there hides a missed mutant.

## Decision

1. **The key is what the mutated function shows.** A mutant's key is the SHA-256 digest of the
   recipe's version, the arguments that cargo-mutants runs with (`MUTANTS_ARGS`), the fingerprints
   of the files that decide how every mutant is built and tested (`.cargo/`, `.config/`,
   `.github/actions/setup/`, which pins cargo-mutants' version, `Cargo.lock`, `Cargo.toml` and
   `rust-toolchain.toml`, taken as the ratchet's outcome key takes an input, ADR-20261204-1241), the
   mutated package's name and `Cargo.toml`, the file's path, the function's name, return type and
   text (the lines it spans, attributes and doc comments included), and the mutation's genre,
   replacement and span relative to the function's first line (`xtask/src/mutants/key.rs`). The
   tests are not in the key, nor are the files they read (workflows, ADRs, fixtures and the rest of
   the tree, which is why the ratchet's own inputs of the root workspace are the whole tree):
   cargo-mutants runs the package's whole suite against every mutant, and that suite and those files
   change in most merges, so a key on them would reuse nothing. Neither is the rest of the package's
   code. The key is its own, not an extension of `ratchet::reuse::Key` as ADR-20261204-1241 foresaw:
   that key covers a workspace's inputs and a diff, and this one a single mutant. It takes that
   key's digest, field encoding and input fingerprints, because a stored outcome stands in for a
   test and so must resist a collision made on purpose (ADR-20261204-1241, alternative "FNV-1a").
2. **Every stored outcome is tested again within seven nights.** Each night tests, in this order:
   the stored outcomes that are seven nights old or older (or dated after tonight, which only a
   wrong store can hold), oldest first; every mutant whose key the store lacks, in the listing's
   order; then more of the oldest stored outcomes, until at least `ceil(stored / 7)` of them are
   tested again (`xtask/src/mutants/plan.rs`). This revalidation bounds what the key leaves out (a
   weakened or added test, a changed file that a test reads, a change in code that the function
   calls or that calls it) to seven nights, the bound that the rotation gave every mutant. Overdue
   outcomes come first, so a night that fell short (a dropped night, a shard out of time, a day of
   many new mutants) is made up on the nights after instead of leaving a backlog that the fixed
   seventh never clears. A night tests at most four shards of 250 mutants, as before. A workspace
   too large for that no longer gets fuller shards (ADR-20261202-1025, point 2): what does not fit
   waits for the next night, and the record says so and fails while any mutant has no outcome or a
   stale one.
3. **The night reports on every mutant and fails on any gap.** After the shards, a record job writes
   the new store (one entry per listed mutant that has an outcome: tonight's, or its stored one) and
   reports every mutant's last outcome. Tonight's outcomes are dated by the night of the plan, so a
   record that runs again on a later day dates them as when they ran. It fails when any listed
   mutant is missed or timed out, tonight or in the store; has no outcome yet; has an outcome more
   than seven nights old; was planned tonight and not tested; or when a shard's outcome names a
   mutant that the listing does not hold. Each shard still fails on its own misses, timeouts and
   time, as before, and on an `outcomes.json` that does not count exactly the mutants that its
   arguments test: the plan writes that count for each shard, its own mutants and the field
   deletions of its files that `--re` does not filter.
4. **Only the nightly run on `main` writes the store.** The store is a text file in the
   Actions cache under keys that start with `mutants-store-1-`. The record job saves it only
   in a scheduled or dispatched run of `post-merge.yml` on `main`, and only from the outcomes
   of that run's own shards, which ran `main`'s code at the run's commit, and not when a
   later run has saved a store already: a record that runs again after the next night keeps
   its report but does not replace the newer store. The plan job restores the newest store of
   the run's scope. GitHub scopes a cache to the ref of the run
   that saved it: a pull request's runs save into their merge ref's scope and a merge group's
   into its queue branch's, and a run on `main` restores neither, so no pull request's code can
   write an outcome into the store. Runs on `workflow_run` and `pull_request_target` do run in
   `main`'s scope and can save into it (`queue.yml` and `review.yml` run on `workflow_run`), so
   such a job must never run a pull request's code where it could save a cache; none does
   today, and none saves under the store's prefix. Since `main`'s workflows decide what
   `main`'s runs save, a change that makes any other job save under that prefix is a change to
   this ADR.
5. **The store stays on GitHub's runners.** The plan and record jobs, on GitHub's runners,
   restore and save it. The shards on the home runner download only this run's
   `mutants-plan-shards` artifact, the arguments that name their mutants and their counts; the
   plan with the
   old store goes as another artifact only to the record job (ADR-20261202-2031, point 5,
   holds).
6. **A lost store starts again.** A store that GitHub evicted or that cannot be read counts as
   empty: the plan says so, every mutant is new, and the nights fail until every mutant has an
   outcome again, about six nights.
7. **A dispatch runs the same plan as the schedule.** The `night` input of ADR-20261202-1025,
   point 5, is gone: the store, not the date, decides what a night tests.
8. **`cargo xtask mutants plan|record` is not a mutation run.** The workflow test that every job
   testing mutants first installs Mesa's software Vulkan (`mutation_jobs_install_software_vulkan` in
   `xtask/tests/workflows.rs`, #335) counts a line as a cargo-mutants run when `cargo` comes before
   a word `mutants`, so it counted the plan and record jobs, which run `cargo xtask mutants
   plan|record` and test no mutant. Its detector now skips a word `cargo` followed right away by
   `xtask mutants plan` or `xtask mutants record`, and tries every other `cargo` or `cargo-mutants`
   word of the command as before. This narrows the check by exactly those two commands: any other
   `cargo xtask` command with a word `mutants` still counts (`cargo xtask mutants run`), and so does
   a cargo-mutants run after them on the same line, in a later command or in the same one
   (`x=$(cargo xtask mutants plan) cargo mutants`); test shapes pin these. Installing the driver in
   the plan and record jobs instead would not do, since the test also forbids a job-level `if:`, and
   the plan job runs only on the schedule and by hand.

## Enforcement

- **The workflow** `.github/workflows/post-merge.yml` (jobs `mutants-full-shards`,
  `mutants-full` and `mutants-full-store`) implements points 2 to 7, and CODEOWNERS on
  `.github/` makes every change to it wait for the code owner (ADR-0015). That is the only check
  that no other job saves under the store's prefix, and that no `workflow_run` or
  `pull_request_target` job runs a pull request's code where it could save a cache (point 4).
- **GitHub's cache scoping** keeps the caches that pull requests and merge groups save out of
  `main`'s restores (point 4). Not enforced in the repository.
- **`cargo xtask mutants`** (`xtask/src/mutants.rs` and its modules, code-owned) computes the
  keys (point 1), the plan (point 2) and the record (point 3), with unit tests.
- **`cargo_xtask_is_not_a_mutation_run`** (`xtask/tests/workflows.rs`) pins point 8:
  `cargo xtask mutants plan|record` is not counted; any other `cargo xtask` command with a
  word `mutants`, and a run after them on the same line, in a later command or in the same
  one, are.
- **The shard step** refuses a plan file without a `--re`, which would test every mutant of
  its files.

## Consequences

- A mutant in code that merged today is tested the next night when the night has room, and
  each night's report covers every mutant. The night's cost stays about where the rotation put
  it: a seventh of the stored outcomes (about 820 of 5,700), or all the overdue ones if more,
  are revalidated each night, plus the new mutants, at most 1,000 in four shards, about 80 to
  90 minutes side by side at 22 seconds a mutant. A day that changes more
  functions than fit (the research measured a day with about 2,900 new mutants) spreads its new
  mutants over the next nights, after the overdue outcomes, and those nights fail until every
  mutant has an outcome.
- Outcomes can be up to seven nights stale, as before, but only for mutants whose function did
  not change. A test that a merge weakens shows within seven nights, as it did under the
  rotation; a fix that adds a test clears a stored miss within seven nights, unless its function
  also changed.
- A stored miss fails every night until it is caught, instead of once a week; while the
  workspace has misses, every night fails, as each night's shards failed before.
- cargo-mutants 27.1 applies neither `--re` nor `--exclude-re` to the mutants that delete a
  field from a struct expression (20 of them in the listing with this change). The `--file`
  filters keep them to a shard's own files, and the plan counts them in each shard's expected
  total; a shard may test a few mutants twice, and the record keeps the worse outcome.
- The cache may evict the store under pressure: the repository's caches share 10 GB. The store
  is about a megabyte and is read nightly. An eviction costs about six failing nights
  (point 6), not wrong outcomes.
- Of two nightly runs at the same time, the earlier saves its store only if the later has not
  saved yet when it looks. If both look before either saves, both save, and the next night
  restores whichever saved last; the other run's outcomes are tested again later. Neither
  case gives a wrong outcome.

## Alternatives considered

- **Keep the rotation.** Rejected: a change waits up to seven nights, and each report covers a
  seventh.
- **Key on the test code too, or on the ratchet's inputs of the root workspace.** Rejected for now:
  the tests that run against a mutant are the package's whole suite, and the ratchet's inputs of the
  root workspace are the whole tree, so the key would change in nearly every merge, as a key on the
  whole crate did on every measured day. Coverage-based test selection (#405) would let a key name
  only the tests that cover the function; then this can change.
- **Retest every stored miss every night.** Rejected: one home-runner shard of 242 mutants had
  21 misses on 2026-12-04, so the workspace likely has hundreds, at about a minute each.
- **Run each mutant from its patch (`--list --json` diffs) without cargo-mutants.** Rejected:
  it would re-implement the baseline, the timeouts, the copy of the tree and the outcome
  classes. cargo-mutants' own `--file` and `--re` filters select exactly the planned mutants
  (checked on all four shards of a cold plan), apart from the field deletions above.
- **The store in a branch.** Rejected: a pull request's workflow from this repository can ask
  for `contents: write` and push to any unprotected branch, so the branch would need a ruleset
  to keep pull requests out, which only the maintainer can set and nothing here can check.
- **The store as an artifact.** Rejected: a run would have to find the last nightly run's
  artifact through the API and check its workflow, event and branch itself, where the cache's
  scoping does that by construction; artifacts also count against the egress limit that has
  already ejected merge-queue runs.
- **`--iterate`.** Rejected: it skips by name, line numbers included, only what was caught
  or unviable,
  and only from a local output directory.

## Evidence

- `cargo mutants --list --json` on 2026-12-04 (`6e92148` plus this change) lists 5,285
  mutants in 1 second; `cargo xtask mutants plan` keys them and writes a cold plan of four
  shards of 250 in under a second. Listing each shard with its arguments gives exactly its
  250 planned names, plus one field deletion in one shard. With the SHA-256 key, the plan of
  the 5,708 mutants of `536e1dc` plus this change takes about 2 seconds in a debug build.
- A shard of 3 planned mutants ran, was recorded, and the next plan moved on to the next 3.
- Run 47282792909 (dispatched 2026-12-04 on the home runner): shard 4/21 tested 242 mutants in
  90 minutes, 204 caught, 21 missed and 17 unviable, about 22 seconds a mutant.
- The research notes on issue #403 (2026-12-04): reuse by function 96%, 46% and 83% from one
  day to the next; by file 71%, 0% and 20%; by crate 0%.
