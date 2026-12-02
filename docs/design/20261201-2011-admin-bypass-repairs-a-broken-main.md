# ADR-20261201-2011: The admin bypass may repair a broken main

- Date: 2026-12-01
- Deciders: maintainer
- Amends: ADR-0022 (point 3: "the admin bypass is for deliberate loosenings" and the Lint
  corpus row; point 8; Consequences: an edit needs a code owner's approval "but never the admin
  bypass")
- Summary: When `main`'s own cases make the ratchet give no verdict on every pull request of a
  kind, the maintainer may merge the pull request that repairs `main` with the admin bypass,
  once a local ratchet run from the repaired base proves it, every other required check passes,
  and the decision is recorded on the pull request.

## Context

ADR-0022 keeps the ruleset's admin bypass for deliberate loosenings (point 8). Point 3 says
that missing evidence is never settled by an approval, and that an honest pull request's remedy
is a change to the pull request or a re-run, not the bypass.

That assumes the base can be judged. It could not after #147, which added a lint UI case
(`lints/ui/recursion_drop.rs`, `holder`) whose expected output was right only in edition 2015,
the edition the lint library's UI test then compiled its cases in. The ratchet compiles the
cases in edition 2024, and before it judges anything it checks that the base's library
reproduces the base's `.stderr` files. From then on the lint corpus gave every pull request
below `lints/` no verdict (#185): missing evidence, which no approval settles. The fix, #186,
was a pull request below `lints/` too, so it got the same no verdict, and so would a revert of
#147. No change to a pull request and no re-run could help, because the broken part was `main`.

The reviewer app approved #186's code and blocked on the route: the bypass was not allowed for
this. The maintainer decided to merge #186 with the bypass, and to record that use here
(https://github.com/namicfd/nami/pull/186#discussion_r4760178645).

#187 closes the hole that let #147 through: the ratchet now also runs the head's lint library
on the head's own UI cases, and a case whose `.stderr` it does not reproduce is a finding before
it merges. `main` can still break in ways no pull request's own check sees: a change outside
`lints/`, where the ratchet runs no lint step, such as a change to the harness itself
(`xtask/src/ratchet/lint.rs`) or to the `cargo-dylint` that CI installs
(`.github/actions/setup`). Since point 4, a broken base gives a pull request below `lints/` more
than no verdict: its own copy of each broken case is a finding too. Either way the pull request
cannot pass, and only the repair route below leads out.

## Decision

1. **The admin bypass may repair a broken `main`.** When `main`'s own cases make the ratchet give
   no verdict on every pull request of a kind, such as every pull request below `lints/`, so
   that no pull request of that kind can prove itself, the maintainer may merge the pull request
   that repairs `main` with the ruleset's admin bypass. All five conditions must hold:
   - **It repairs `main`.** The pull request fixes the cases or the harness that break the
     base's check, and changes nothing else that the repair does not need. The repair may be
     an edit to existing rule code, as #186 was.
   - **A local ratchet run from a fixed base proves it.** The author runs `cargo xtask ratchet`
     with a base that is `main` with the repair applied, and as the head that tree plus one new
     clean UI case (`lints/ui/<name>.rs` with `fn main() {}` and no `.stderr`), so that the
     head differs below `lints/` and the lint steps run; a head equal to the base skips every
     step. In that run, each step that `main`'s cases stopped (for a broken lint corpus: `lint
     corpus`, `lint library`, `lint cases` and `lint head cases`) reaches a result, with no
     finding and no failure: the summary's `Checks run` names `lint-corpus` and `end-to-end`,
     no line says `Not judged`, and the only unproven items are those of `--no-mutants` and
     `--no-review`. The pull request description gives the command and that summary.
   - **Its Rust code in the rule paths is mutation-tested in that exact form,** as ADR-0022
     point 3 asks of rule text. The evidence is the `ratchet` check's own run on the pull
     request's head, whose observing job mutates the rule-path diff, `lints/src/` included,
     whatever the lint corpus gave. Its summary has no finding, no `Not judged` line for
     `mutants` or `null mutant` (no timed-out mutant, no missing or broken run), and no
     unproven item that names a hunk without a mutant: each changed Rust hunk in a rule path,
     test code apart, has a caught mutant of its own. Its only other `Not judged` lines are
     those of the steps that `main`'s cases stop. A repair whose rule-path changes are only UI
     cases, their `.stderr` files or test code has no Rust to mutate, and needs nothing more
     here. A change outside the rule paths, such as the ratchet's harness, is trusted core:
     the ratchet never mutates it, and the code owner reads its diff, as for any core change.
     The code owner who records the decision reads the summary and that diff before
     approving. Neither the local run, whose diff holds only the probe case, nor CI's advisory
     `mutants` job, which never mutates `lints/`, stands in for it. #186 came before this
     condition.
   - **Every other required check passes on the pull request's head.** Only `ratchet` may be
     without a verdict. `lints (UI tests)` and `gate` run the repaired cases and the rest of
     the tree, and the bypass would skip them too.
   - **The maintainer's decision is recorded on the pull request,** by a code owner, naming
     the broken base and the issue that tracks it.
2. **Nothing else changes.** Any other no verdict, and any finding, is not bypassed this way:
   point 3's invariant, that a verdict with a finding fails whoever approved, stands. Deliberate
   loosenings keep point 8's route.
3. **The first use was #186** (fixing #185), decided at the link above.
4. **The lint corpus also judges the head's own cases** (#187). ADR-0022's Lint corpus row
   compiles only the base's cases. The ratchet now also runs the head's library on the head's
   own UI cases, in the observing job and under a random package name of its own, as the run on
   the base's cases is. It must reproduce the head's `.stderr` files as the base's run must
   reproduce the base's: each located error there is a diagnostic of the run, and each
   diagnostic of a declared lint is located there. Each place where it does not is a finding on
   the pull request. A declared lint's diagnostics are judged at every level; notes and
   diagnostics without a lint code are left to the UI test, and a head without UI cases gets no
   verdict. A pull request below `lints/` can no longer bring a top-level case of `lints/ui`
   that the ratchet's package run of the cases, the base's check for the next pull request,
   does not reproduce. The head's cases are not also planted in a crate, as the base's are for
   the end-to-end check, and entries of `lints/ui` other than top-level `.rs` files are judged
   by neither check (#208).

## Enforcement

- Point 1 is the maintainer's judgement: only the maintainer holds the bypass, and no check can
  tell a repair from another use of it. The five conditions are on the pull request, where the
  reviewer app and the sampled audits (ADR-0008) read them; the required checks' results are on
  its head commit.
- Point 4: the ratchet's `lint head cases` step (`xtask/src/ratchet/lint.rs`; tests
  `the_head_s_own_ui_cases_must_reproduce_their_stderr` and
  `a_mismatch_on_an_unchanged_case_points_at_the_base` in `xtask/tests/ratchet.rs`) compares
  the located errors and the declared lints' diagnostics of each of the head's `.stderr` files
  with the head's library run through the ratchet's harness.
  It never runs the UI test itself, but the UI test compares the same `.stderr` files, so a case
  that both pass is compiled alike by the two (#187).

## Consequences

- A broken `main` is repaired by one pull request, instead of waiting for a route that does not
  exist.
- The bypass skips every required check, not only `ratchet`. Because every other required
  check must pass, only `ratchet` is skipped in effect. Its steps that `main`'s cases stop are
  replaced by the local run from the fixed base; its mutation steps still run on the head and
  are read; its rule-set, tidy-corpus and end-to-end steps still run and must find nothing; and
  the review reads the rest. The bypass shows on the pull request.
- A repair should be rare: each one means a check let a broken case through, which is a
  guardrail gap to file and close, as #187 closes #147's.

## Alternatives considered

- **Let a pull request judge with its own cases when the base's are broken.** The pull request
  would choose the corpus that judges it. Rejected.
- **Revert the pull request that broke `main`.** A revert is a pull request of the same kind and
  gets the same no verdict, so it needs the bypass as well, and it throws away the work.
- **Let a code owner's approval settle this no verdict.** Point 3 never settles missing
  evidence, so that a broken run is fixed rather than approved. An exception would let an
  approval stand in for a lint corpus that was never judged, on every pull request while `main`
  stays broken, not only on the one that repairs it.

## Evidence

- #147 added the case; #185 found that every pull request below `lints/` got no verdict after
  it; #186 fixed it and was merged with the bypass on the maintainer's decision; #187 is the
  guardrail gap and its fix.
