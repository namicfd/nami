# ADR-20261203-2351: The advisory mutants job leaves out the mutants that the ratchet tests

- Date: 2026-12-03
- Deciders: maintainer
- Amends: ADR-0009 (Decision, the gate's line "`cargo mutants --in-diff` on the PR's changes"),
  for the advisory `mutants (diff)` job of `mutants.yml` only
- Summary: `mutants.yml` tests the mutants of a pull request's changed lines, except in the
  changed rule-path Rust sources that the required `ratchet` already mutation-tests
  (ADR-0022), which it leaves out with `--exclude` and names in its summary. The base's xtask
  decides which those are, as it does for the ratchet, so the two checks together still
  mutate every changed line.

## Context

ADR-0009 runs `cargo mutants --in-diff` on a pull request's changes, advisory until it fits its
time budget. `mutants.yml` does that, on up to `SHARDS_MAX` (8) runners a push. ADR-0022 then
made the `ratchet` a required check, and its observe step runs `cargo mutants --in-diff` on the
changed rule-path Rust sources, the tidy rule modules below `xtask/src/tidy/` among them, and
fails on a missed mutant. A pull request that changes those files had each of their mutants
tested twice, once by each check: runner time spent for nothing (#210).

The strict-rust plan says a narrower `--in-diff` gate needs an amendment of ADR-0009 first
(`docs/exec-plans/active/strict-rust/plan.md`, before its Tasks). This ADR is that amendment,
for the duplicate only.

## Decision

1. **`mutants (diff)` leaves out the changed paths whose mutants the ratchet tests:** the rule
   paths that are Rust sources below the source directory of a workspace that the ratchet
   mutates (`xtask/src/` and `lints/src/`). Every other changed Rust file of the root
   workspace is tested there as before, a file that the pull request itself makes a rule path
   among them. (A symbolic link at such a path is listed too; see Consequences.)
2. **The base decides.** The list comes from the base's xtask, run from the test merge's first
   parent, the commit whose xtask the ratchet runs (`guardrails.yml`, `ratchet (head)`), with
   `cargo xtask ratchet rule-paths --base <base ref> --head <PR commit>`. A base without that
   command leaves nothing out.
3. **The job names the paths it passed to `--exclude`**, in its step summary. Some of them may
   have no mutants there: a deleted path, or one below `lints/`, which is not in the root
   workspace.
4. **The exclusion lasts while the ratchet's mutation testing is required and blocks on a
   missed mutant.** A change that makes the ratchet skip mutants of a pull request, or stop
   blocking on them, removes the exclusion in the same pull request.

## Enforcement

- Point 1: `ratchet::scope::changed_rule_paths` keeps a changed path only if `is_rule_path`
  holds and `ratchet::mutants::is_mutated` does, which tests the same source directories as
  the ratchet's own selection (`sources` in `xtask/src/ratchet/mutants.rs`). The unit test
  `the_mutated_rule_paths_are_kept_in_order` and the end-to-end test
  `rule_paths_are_the_changed_rule_paths_since_the_merge_base` in `xtask/tests/checkout.rs`
  pin what is kept. `mutants.yml` passes each listed path as `--exclude` to the counting run
  and to every shard.
- Point 2: the steps "Check out the base next to the PR" and "List the changed rule paths" in
  `mutants.yml`, which CODEOWNERS gives to the code owner.
- Point 3: the step summary written by "Count the mutants and split them into shards".
- Point 4: no check; a reviewer of such a change to the ratchet reads this ADR.

## Consequences

- A pull request that changes the rule-path Rust sources holds fewer runners: their mutants
  are tested once, by the ratchet.
- Those mutants are tested under the ratchet's limits, not `mutants.yml`'s: 300 seconds a
  mutant instead of 120. A timed-out mutant gives the ratchet no verdict, so it still blocks.
- The ratchet mutates on the pull request's run. In the merge queue its observe runs with
  `--no-mutants` when the base's judge can read carried evidence, and the judge reads the pull
  request's mutation evidence instead (ADR-0022). `mutants.yml` runs only on pull requests, so
  the mutants it leaves out were tested on the same event.
- A symbolic link at a rule path is listed and left out, though the ratchet does not mutate
  it. The ratchet refuses a head that holds a symbolic link, which only a code owner can
  settle, so such a pull request does not merge on the ratchet's proof.
- When `mutants (diff)` becomes required, as ADR-0009 plans, the two required checks still
  cover every changed line between them.

## Alternatives considered

- **Keep testing the mutants twice.** Simple, but it spends up to eight runners a push on
  results the required check already has.
- **List the rule paths with the pull request's own xtask.** A pull request that adds a path
  to `RULE_PATHS` would leave that file's mutants out of `mutants.yml`, while the base's
  ratchet treats it as core and does not mutate it. Nothing would test them.
- **Leave out every changed rule path.** A rule path that is Rust but outside a source
  directory, such as a `.rs` file below `xtask/fixtures/tidy/`, is not mutated by the ratchet,
  so it stays in `mutants.yml`.

## Evidence

- #210, found in #207: the duplicate runs.
- `xtask/src/ratchet/mutants.rs`, `observe` and `sources`: the ratchet mutates the changed
  rule-path Rust sources below `xtask/src/` and `lints/src/`, selected by the base's
  `RULE_PATHS`.
- `xtask/src/ratchet.rs`, the scope step: a head that holds a symbolic link is refused.
