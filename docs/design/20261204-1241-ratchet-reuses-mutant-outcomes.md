# ADR-20261204-1241: Ratchet reuses mutant outcomes

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0022 (point 3, the Mutants row: where a mutation run's outcomes may come from;
  point 5, the jobs: what `ratchet (pull request head)` gives `ratchet (head)`)
- Summary: A pull request's new head reuses the mutation and null-mutant runs of its previous
  observation for each workspace whose outcome key is the same: the workspace's build and test
  inputs in the head, and the base text of each mutated file. The judge computes the key again
  from the trees and gives no verdict when a reused run's key differs. A changed input runs the
  mutants again.

## Context

Mutation testing is most of a rule-path ratchet run: 640 s of 662 s locally on #375's diff
(62fd48f, 64 mutants of `xtask/src/tidy/manifest.rs`). The issue that asked for this (#403)
assumed that the merge queue tests those mutants again. It does not: since ADR-0022's merge
queue section, a merge group observes with `--no-mutants`, and the judge reads the pull
request's own mutation evidence (`ratchet judge --carried`) when the rule-path diffs are
identical. The only queue path that still runs mutants is a base whose ratchet cannot read
carried evidence, which no longer exists on `main`.

The repeated runs happen before the queue. `ratchet (head)` observes every push of a rule-path
pull request from scratch: GitHub's test merge of the pull request head into `main` as it is at
that moment. It runs every mutant of the rule-path diff again, even when nothing that the runs
depend on changed in that test merge since the previous observation:

- for a lint change, any push while `main` brought no change below `lints/`, which few pull
  requests touch;
- for any change, a fix to the ADR, the description of a check in `docs/`, or anything else
  outside the workspace, which review rounds often ask for, while `main` did not move in the
  workspace's inputs;
- the push that ADR-0022 asks for after a merge group's carried diff differs, for the
  workspace whose diff and inputs did not change.

Each such push costs the whole mutation run again, 10 to 40 minutes of the checks runner.

## Decision

1. **The outcome key.** The key of a workspace's mutation run (`ratchet::reuse::Key`) is:
   - the fingerprint of the workspace's build and test inputs in the observed head, which on a
     pull request is GitHub's test merge, so `main`'s side counts too: for `xtask` the
     directories `xtask/`, `.cargo/`, `.config/` and `.github/actions/setup/` and the files
     `Cargo.toml`, `Cargo.lock` and `rust-toolchain.toml`; for `lints` the directories `lints/`,
     `.cargo/` and `.github/actions/setup/`. They hold the code and tests, the lockfile, the
     toolchain, cargo's and nextest's configuration, and the pinned versions of cargo-mutants
     and nextest;
   - the path and base text of each mutated file, which with its head text (an input) decide
     the diff that cargo-mutants is given, and so which mutants it lists.

   Every fresh mutation and null-mutant run whose key can be read records it; one that cannot
   be read is said on stderr, and those runs are never reused. The key is one line that starts
   with its version, `outcome-key-1`.
2. **Reuse.** `ratchet observe --prior <file>` reads the pull request's previous observations.
   For a workspace whose key equals the key that a previous mutation run records, the observer
   takes that run and its null-mutant run as they are, marked with the observation they came
   from, and runs neither. Only a run pair that reached an outcome is taken: a mutation run that
   exited 0 or 2 (caught or missed), with a null-mutant run that passed where there are mutants,
   and no failure recorded for the workspace. A timeout runs again. A previous observation that
   cannot be read is left out with a warning, and every mutant runs.
3. **The judge checks the key.** For a reused run, the judge computes the key of the trees that
   its evidence observed (the trees judged, or the carried trees in a merge group) and compares
   it with the recorded one. Another key, or one that cannot be computed, fails the mutation or
   null-mutant step: no verdict, and no missed mutant of that run is a finding. A fresh run is
   judged as before, so observations without keys are still read.
4. **Where the previous observation comes from.** On a `pull_request` event of a branch in this
   repository, `ratchet (pull request head)` takes the newest of the three latest completed
   `guardrails` runs on the pull request's branch whose `ratchet (head)` job succeeded and whose
   `ratchet-observations` artifact downloads, and hands its `observations.json` on as the
   artifact `ratchet-prior`. `ratchet (head)` passes it as `--prior` when the base's ratchet
   reads that option. A fork's pull request and a merge group get none. Finding none never
   fails the job.

## Enforcement

- `ratchet::reuse` tests: `the_key_follows_the_inputs_and_the_diff` (a change to each entry of
  each workspace's inputs, the base side of the diff and the set of mutated files change the key;
  a document and the other workspace's own inputs do not), `only_outcomes_under_the_same_key_are_reused` (point 2's conditions) and
  `the_judge_checks_a_reused_run_s_key` (point 3).
- `a_new_head_reuses_the_outcomes_of_the_same_inputs` (`xtask/tests/ratchet.rs`): with the
  previous observation, a head with a new document runs no cargo-mutants and passes with the
  reuse note; the same reused run judged against a head with a new test is no verdict; observed
  again, that head runs the mutants under another key.
- Point 4 is workflow text in `guardrails.yml`; nothing tests it. A step that finds nothing, or
  a wrong observation, costs a fresh run or no verdict, never a pass, because the judge checks
  every reused run's key.

## Consequences

- A push that leaves a workspace's key unchanged takes seconds for that workspace's mutants
  instead of minutes (Evidence). The key follows the test merge, so it changes whenever `main`
  moved in the workspace's inputs since the previous observation, whether or not the pull
  request merged `main`. Lint pull requests gain the most: `main` rarely moves below `lints/`.
  An xtask rule pull request gains only on pushes outside its inputs while `main` did not move
  below `xtask/`; most days some pull request changes a file there, and then every mutant runs
  again, as without this ADR.
- **What the key leaves out, the known limit.** A test may read files of the checkout at run
  time that are not among the inputs: some xtask tests read the workflows, the ADRs or
  `docs/TIGER_STYLE.md`. A change to one of them between two observations does not run the
  mutants again, so a mutant that only such a file's old content caught counts as caught. The
  merge queue's carried evidence already leaves out the same and more, every change to the
  trusted core (ADR-0022, point 5), so the reused evidence is never older, by what it leaves
  out, than evidence that a merge accepts today. Adding `docs/` and `.github/` to the inputs
  would close the gap and leave almost no push to reuse.
- Tool versions outside the CI setup, such as a local cargo-mutants, are not in the key. In CI
  the setup action pins them, and it is an input.
- The key is built from two 64-bit FNV-1a hashes, of the inputs and of the diff's base side,
  like the tree fingerprints, which stops honest mistakes,
  not a chosen collision: the threat model of ADR-0022, point 4.
- A store of nightly outcomes keyed per mutant (#404) extends `ratchet::reuse::Key` with the
  mutated function's text and the mutation, under a new key version.

## Alternatives considered

- **Reuse in the merge queue only, as #403 proposed.** The queue already reuses everything it
  can (Context); there was nothing to save there.
- **Key on the whole head tree.** Sound against every file a test reads, but a push that
  changes nothing at all is the only one that could reuse it, which a re-run already covers.
- **Key on the mutated files only.** Reuses after almost every merge of `main`, but a test
  added or removed elsewhere in the crate would not run the mutants again: a mutant that a
  deleted test caught would still count as caught.
- **Let the judge fetch the previous observation itself.** It would need the earlier trees as
  well as the record, as the carried evidence does. Recording the key in each run lets the judge
  check a reused run against the trees it already has.

## Evidence

- Measured locally on 2026-12-04 on #375's rule-path diff (62fd48f, 64 mutants of
  `xtask/src/tidy/manifest.rs`), on a 32-thread host with a load average of 60 to 100 from other
  sessions: `ratchet observe` of the head without `--prior` took 1,994 s, all 64 mutants caught.
  The same head with a new file in `docs/` and `--prior` set to the first observation took
  85 s (building the head's xtask, the corpus and end to end), and ran no cargo-mutants. Both
  observations judged the same: 64 mutants, none missed, and the same verdict and unproven
  items. On a quiet host the mutation run is the 640 s of Context, so a push that keeps the
  key saves about that much there.
- Merge group runs of 2026-12-04 (47322884748, 47327823255): `ratchet (head)` with `--no-mutants`
  took 12 to 13 minutes on GitHub's runners with a cold cache, none of it mutation testing.
- Research notes on #403 (session b99515b8, 2026-12-04): keys per whole crate reused 0% of
  outcomes from one day to the next, keys per file 0 to 71%, keys per function 46 to 96%.
