# ADR-20261204-1241: Ratchet reuses mutant outcomes

- Status: Superseded by ADR-20261205-1116
- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0022 (point 3, the Mutants row: where a mutation run's outcomes may come from;
  point 5, the jobs: what `ratchet (pull request head)` gives `ratchet (head)`)
- Summary: A pull request's new head reuses the mutation and null-mutant runs of its previous
  observation for each workspace whose outcome key is the same: the files in the head that the
  workspace's build and tests read, and the ratchet's code that drives its runs (for `xtask`
  the whole tree; for `lints` its own directory, the configuration that applies to it and the
  ratchet's code), and the base text of each mutated file. The judge
  computes the key again from the trees and gives no verdict when a reused run's key differs.
  A changed input runs the mutants again.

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
depend on changed in that test merge since the previous observation. For a lint change that is
any push outside the lints' inputs (Decision, point 1) while `main` brought no change in them,
such as a fix to the ADR or to the description of a check, which review rounds often ask for. Each such push costs
the whole mutation run again, 10 to 40 minutes of the checks runner.

## Decision

1. **The outcome key.** The key of a workspace's mutation run (`ratchet::reuse::Key`) is:
   - the digest of the files in the observed head that the workspace's build and tests read,
     and of the ratchet's code that drives its runs. On a pull request the head is GitHub's
     test merge, so `main`'s side counts too. For `xtask` that is the whole tree: its tests
     read the workflows, the ADRs, the lint library's cases, the hooks' settings and
     CODEOWNERS, and tidy's own test checks every file. For `lints` it is the directories
     `lints/` (the code, tests, UI cases, lockfile and pinned nightly), `.cargo/` (cargo's
     configuration) and `.github/actions/setup/` (the pinned versions of cargo-mutants and
     nextest), and the ratchet's code that writes the diff, gives cargo-mutants its flags and
     stops a null-mutant run that overruns: `xtask/src/ratchet.rs`, `xtask/src/ratchet/` and
     `xtask/src/hook.rs`. In CI the base's ratchet observes (ADR-0022), and the test merge
     holds `main`'s side of that code, so a change to it on `main` changes the key; a pull
     request's own change to it changes the key too, though the base's code runs;
   - the path and base text of each mutated file, which with its head text (an input) decide
     the diff that cargo-mutants is given, and so which mutants it lists.

   Both parts are SHA-256 digests over length-prefixed fields, so that no other inputs can be
   made on purpose to give the same key. Every fresh mutation and null-mutant run whose key can
   be read records it; one that cannot be read is said on stderr, and those runs are never
   reused. The key is one line that starts with its version, `outcome-key-1`.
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

- `ratchet::reuse` tests: `every_input_is_in_the_key` (a change to each input of each
  workspace, a file or below a directory, changes that workspace's key, and the other's only
  where the path is its input too), `the_key_follows_the_inputs_and_the_diff` (a document changes xtask's key and not the
  lints'; the base side of the diff and the set of mutated files change it; the base's other
  files do not), `only_outcomes_under_the_same_key_are_reused` (point 2's conditions) and
  `the_judge_checks_a_reused_run_s_key` (point 3).
- `ratchet::digest::sha256_matches_the_standard_vectors`: the digest is FIPS 180-4's.
- `a_new_head_reuses_the_outcomes_of_the_same_inputs` (`xtask/tests/ratchet.rs`): observed
  again with the previous observation, the same head runs no cargo-mutants and passes with the
  reuse note; a reused null run under another key is no verdict; the reused runs judged against
  a head with a new document are no verdict; observed again, that head runs the mutants under
  another key.
- Point 4 is workflow text in `guardrails.yml`; nothing tests it. A step that finds nothing, or
  a wrong observation, costs a fresh run or no verdict, never a pass, because the judge checks
  every reused run's key.

## Consequences

- A push that leaves a workspace's key unchanged takes seconds for that workspace's mutants
  instead of minutes (Evidence). The key follows the test merge, so it changes whenever `main`
  moved in the workspace's inputs since the previous observation, whether or not the pull
  request merged `main`. Lint pull requests gain when their review rounds change only the ADR
  or other text while `main` did not move in their inputs: of `main`'s 190 commits from
  2026-11-20 to 2026-12-04, 20 changed `lints/` and 46 the ratchet's code or the hooks. An
  xtask rule pull request gains only
  when its test merge did not change at all, since every file is an input, so for xtask this
  ADR changes almost nothing today; a key per mutant (#404) is what can make its reuse useful.
- **What the key leaves out, the known limit:** what is not in the tree: the runner, and with it
  the number of mutants that cargo-mutants tests at once (`--jobs`, from the runner's threads,
  ADR-20261203-1958), and the versions of tools that the CI setup does not pin, like a local
  cargo-mutants. In CI the setup action pins them, and it is an input. For `lints`, also the
  files outside its inputs: the rest of `xtask/` and the workflows. A change there that
  altered a lint run, or a file outside `lints/` that a lint test came to read, would not run
  its mutants again; today the lint library's tests read only `lints/`.
- A store of nightly outcomes keyed per mutant (#404) extends `ratchet::reuse::Key` with the
  mutated function's text and the mutation, under a new key version.

## Alternatives considered

- **Reuse in the merge queue only, as #403 proposed.** The queue already reuses everything it
  can (Context); there was nothing to save there.
- **For xtask, key on its build inputs only** (`xtask/`, the manifests, lockfile, toolchain and
  configuration). That would reuse across a push that changes only documents, but xtask's tests
  read files outside those (the workflows, the ADRs, every file for tidy's own test), so a
  mutant caught only by a file's old content would still count as caught.
- **Key on the mutated files only.** Reuses after almost every merge of `main`, but a test
  added or removed elsewhere in the crate would not run the mutants again: a mutant that a
  deleted test caught would still count as caught.
- **FNV-1a, as the tree fingerprints use.** A key that lets evidence through must resist a
  collision made on purpose, which a 64-bit FNV-1a does not; no crate may be added
  (ADR-0001), so SHA-256 is written in `ratchet::digest` and pinned by the standard's vectors.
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
  items. That run used an earlier, narrower key for xtask, under which a document was not an
  input; under this ADR's key that push runs the mutants again. The figures stand for any push
  that keeps a workspace's key: on a quiet host the mutation run is the 640 s of Context, so
  such a push saves about that much.
- Merge group runs of 2026-12-04 (47322884748, 47327823255): `ratchet (head)` with `--no-mutants`
  took 12 to 13 minutes on GitHub's runners with a cold cache, none of it mutation testing.
- Research notes on #403 (session b99515b8, 2026-12-04): keys per whole crate reused 0% of
  outcomes from one day to the next, keys per file 0 to 71%, keys per function 46 to 96%.
