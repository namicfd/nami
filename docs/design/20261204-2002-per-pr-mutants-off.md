# ADR-20261204-2002: No mutation testing on pull requests

- Date: 2026-12-04
- Deciders: maintainer, recorded on PR #449
  (https://github.com/namicfd/nami/pull/449#discussion_r4806177484)
- Amends: ADR-0009 (the advisory `cargo mutants --in-diff` check on a pull request's changes),
  ADR-0022 (point 3, the Mutants row and the null mutant; point 4, what an additive diff rests
  on; point 5, the merge queue's carried evidence; Enforcement; Consequences, the jobs' time)
- Summary: No mutation testing runs on a pull request or in the merge queue: it is no part of the
  ratchet's verdict, and the advisory `mutants (diff)` workflow is gone. Every other check of the
  ratchet is unchanged. The nightly `mutants (full)` run reports missed mutants of `crates/` and
  `apps/` after merge; the project's own tools have no mutation testing in CI.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the Summary, points 1, 2, 5 and 6,
  Enforcement and Consequences say what holds since ADR-20261204-1926, ADR-20261205-1116 and
  ADR-20261222-1311; Amends and the Context stand without the ADRs on per-PR mutation runs that are
  gone

## Context

A rule-path pull request's `ratchet (head)` job ran `cargo mutants --in-diff` and the null mutant
on every push: up to 120 minutes, holding a 6-vCPU slot of the maintainer's home runner
(ADR-20261203-0937). Reusing outcomes between pushes only helps when the inputs did not change.
Every pull request also ran the advisory `mutants (diff)` workflow (`mutants.yml`, ADR-0009) on up
to 8 GitHub runners a push, leaving out the base's rule paths. The maintainer, on 2026-12-04,
about PR #356: "let's please kill 356 and wait until per-PR mutation checks were turned off. this
is crazy." Their standing position: "no mutation tests on every PR unless they get very cheap".

Until then a judge run with `--no-mutants` recorded "mutation testing was skipped" as missing
evidence, which no approval settles. So the flag could not simply be passed on a pull request: every
rule-path PR would have stayed at no verdict.

## Decision

The maintainer's decision, recorded by the code owner on PR #449
(https://github.com/namicfd/nami/pull/449#discussion_r4806177484): per-PR mutation testing is off,
in the ratchet and in the advisory `mutants (diff)` job, and the nightly run is the mutation check.

1. **The ratchet's mutation testing is off on every pull request and merge group.** No toggle, no
   shadow run: off. The ratchet has no code for it any more (ADR-20261205-1116, point 1).
2. **No missing evidence.** The verdict does not record mutation testing as unproven. It rests on
   the other checks, which are unchanged: the scope, the rule set, the observations, the tidy,
   workspace and lint corpora with end to end, the class and the review gate.
3. **The additive route's proof** is that every case `main` writes down still holds and the
   rule tables only tighten; "mutation testing misses nothing" is no longer part of it.
4. **No advisory per-PR run either.** `mutants.yml`, whose only trigger was a pull request, is
   removed. Its exclusion of the ratchet's rule paths goes with it: no per-PR mutation run is
   left, in the ratchet or elsewhere.
5. **Mutation evidence after merge.** The nightly `mutants (full)` run (ADR-20261202-2031) tests
   every mutant of `crates/` and `apps/` (ADR-20261222-1311) and reports a missed one after merge.
   It does not mutate the project's own tools, so the ratchet's rule code and the dylint lints get
   no mutation testing in CI.
6. **The rule, not an interim.** This was an interim until the cargo-gamma ADR (#443) decided on a
   capped per-PR run. ADR-20261204-1926, point 2, decided against one: per-PR runs can be revisited
   once mutation runs are much cheaper, by a new ADR.

## Enforcement

- The ratchet's steps hold no mutation step, and `ratchet observe` and `ratchet judge` refuse
  `--no-mutants` as an unknown option (ADR-20261205-1116, Enforcement).
- `ratchet (head)` has 15 minutes on a pull request. In a merge group it has what ADR-20261206-1739,
  point 1, gives.
- `.github/workflows/mutants.yml` is deleted. `mutation_jobs_install_software_vulkan` in
  `xtask/tests/workflows.rs` finds every job of any workflow that tests mutants with cargo-gamma,
  and expects exactly `post-merge.yml`'s `mutants-full`, so a new one is seen.

## Consequences

- A rule-path PR's ratchet takes minutes instead of up to two hours, and holds the home runner that
  long; no pull request holds runners for mutation testing.
- **Known gaps:**
  - a change whose tests do not pin its code merges; in `crates/` and `apps/` the nightly reports
    its missed mutants after merge, as a red `mutants (full)` shard for someone to fix, and in the
    project's own tools nothing does;
  - a changed hunk without a mutant of its own is no longer unproven, since nothing places mutants
    on a PR;
  - the null mutant runs nowhere, so a test that pins the source text of the file it tests
    (ADR-0022, point 3) through an existing helper is left to review (the class still refuses one
    that names `include_str!`, `file!`, `env!` or `fs`);
  - the merge queue no longer compares the queued rule-path diff with an observed one, which guarded
    the window of a push just before `ratchet (pull request head)` reads the head. The rest of the
    ratchet judges the group's own trees, and an edit's review gate needs an approval of the new
    head, which does not exist seconds after its push.
- The code for mutation runs, their reuse (`--prior`) and carried evidence (`--carried`), `cargo
  xtask ratchet rule-paths`, the merge group's download of the carried evidence and the automatic
  re-queue stayed at first. ADR-20261205-1116 removed them all.
- The `strict-rust` plan's task `miri`, whose first part would have made `mutants (diff)` a required
  check (ADR-0009), had no workflow left for that part, so the plan withdrew it.

## Alternatives considered

- **Keep mutation testing and count it as missing evidence when skipped.** That is the
  behaviour this replaces: every rule-path PR would get no verdict with the flag passed.
- **Keep `mutants.yml` on pull requests, with its exclusion amended.** It is still a per-PR
  mutation run on every push, which the maintainer's position rules out.
- **A capped per-PR run, or a shadow run beside the verdict.** That was #443's question, with
  cargo-gamma's cost in hand; the maintainer asked for it off at once, without a toggle.
- **Remove the mutation code from the ratchet in the same change.** More change, while #443 could
  still bring a capped run back. ADR-20261205-1116 removed it later.

## Evidence

- The maintainer's words of 2026-12-04, relayed by their supervisor session, quoted in Context,
  and the code owner's decision on PR #449, linked in Decision.
- ADR-0022, Consequences: "On a pull request, the head job has 120 minutes". Mutation testing was
  640 s of 662 s of a local rule-path ratchet run on #375's diff.
