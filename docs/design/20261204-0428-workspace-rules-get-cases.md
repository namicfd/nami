# ADR-20261204-0428: Workspace rules get cases

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0022 (point 1, the rule paths and the trusted core; point 3, the checks;
  Consequences)
- Summary: A tidy workspace rule may have workspace cases, small trees in
  `xtask/fixtures/workspace/<rule-id>/`, and the ratchet requires the head's
  `cargo xtask tidy --root` to report the case's rule at least wherever the base's tidy does
  on a firing case, and not at all on a passing one. With
  cases for their rules, `xtask/src/tidy/workspace.rs` and `xtask/src/tidy/rules_doc.rs`
  become rule paths, and so do the cases.
- Changed: 2026-12-23, #1123, ruled by the maintainer: the known limit of the `planned-task` case,
  the ratchet runs no mutation testing (ADR-20261204-2002)
- Changed: 2026-12-23, #1178, ruled by the maintainer: point 5, a new workspace rule and most of
  the core have no code owner (ADR-20261222-1353)

## Context

ADR-0022 lets a change to a rule path merge on the ratchet's proof, because every rule in a
rule path has a case the ratchet runs through the head's tools. Tidy's workspace rules judge a
whole tree, not one file, so a tidy fixture cannot hold their cases. ADR-0022 therefore kept
their code in the trusted core (point 1: "the workspace rules, which have no cases"), and issue
#54 recorded the gap: every change to the `#[expect]` budget's count, to `rules-doc` or to
`planned-task` waited for the maintainer, even one that only tightened. Their only tests were
the PR's own, `broken_workspace()` in `xtask/src/tidy.rs`, which a PR can change along with the
rule.

#54 also named a gap in a rule path: the assertion count in `rust_source.rs` fed both
`unasserted-function` and `assertion-density`. That count has since moved to
`xtask/src/tidy/assertions.rs`, in the core, so the gap is closed there.

## Decision

1. **Workspace cases.** A workspace case is a whole tree written as one text file in
   `xtask/fixtures/workspace/<rule-id>/`, the directory that names the case's rule: a firing
   case, `<case>.fires.fixture`, on which the rule fires, or a passing case,
   `<case>.passes.fixture`, on which it does not. Each of its files follows a line
   `==> <path> <==`, and its text is the lines up to the next such line. A rule may have several
   cases. The `#[expect]` budget has firing cases with a budget one below the count, one above
   it, and one that is not a number, and a passing case whose budget equals the count: the
   rule fires on a count off in either direction, so only the passing case shows a head that
   counts one `#[expect]` more or fewer. Assertion density has a firing case with one crate per
   kind of counted function, each holding one such function with one assertion, beside test
   code, short functions, comments and strings that hold assertions and do not count.
2. **The check.** It is part of the tidy corpus step of ADR-0022, point 3, and its findings are
   named `ratchet-workspace-corpus`.
   - The observer writes each base case into a scratch directory and runs the head's
     `cargo xtask tidy --root` on it.
   - The judge writes the case again, runs the base's tidy on it, and compares the
     `(path, line)` pairs at which each reports the case's rule. On a firing case, each pair of
     the base's that the head does not report is a finding. On a passing case, each pair that
     the head reports is a finding. Reports of other rules are not compared.
   - A case without its run, a run whose exit code disagrees with the violations it printed, a
     run of no case, a firing case whose rule the base's own tidy does not report, or a passing
     case on which it does, gives no verdict, and no approval settles it.
   - The cases are part of the corpus fingerprint, so the observations must be of the base's
     cases.
3. **A firing workspace case is a firing case.** The rule-set check counts a firing
   workspace case as a rule's firing case: in the base for a rule of the base, and in the head
   for a new rule.
4. **New rule paths.** `/xtask/fixtures/workspace/`, `/xtask/src/tidy/rules_doc.rs` and
   `/xtask/src/tidy/workspace.rs` join `RULE_PATHS`, and so lose their owner in
   `.github/CODEOWNERS`. The two modules join `RULE_MODULES`, so that every rule id they name
   needs a case. Neither calls a `check_*` function outside its tests: the calls to their
   rules are in `check_tree` in `tidy.rs`, which stays core, and that is what keeps them. Their rules have cases: `expect-budget`,
   `assertion-density`, `rules-doc` and `planned-task` have workspace cases, and
   `snapshot-draft` already had tidy fixtures. ADR-0022's list of workspace rules in the trusted
   core shrinks to `tidy/assertions.rs` (assertion density's threshold, cut-off and count),
   the ADR rules and the plan rules in `task/plan.rs`. `tidy.rs`, which calls the workspace
   rules, stays in the core as the walk.
5. **What newly merges without the code owner.** Once the ratchet passes:
   - a new workspace case, as an additive data file;
   - an additive change to `workspace.rs` or `rules_doc.rs` under ADR-0022, point 2. A new
     workspace rule is still called from `check_tree` in `tidy.rs`, which is core but has no
     owner, so a PR that adds one needs the reviewer app's approval (ADR-20261222-1353);
   - an edit to existing code in these two files, with the reviewer app's approval of the head
     instead of the maintainer's: how the `#[expect]` budget counts and compares, how
     assertion density groups files into crates and words its finding, which files are
     snapshot drafts, `rules-doc`, `planned-task`, and the rules document that
     `cargo xtask rules` prints;
   - a changed or deleted workspace case, also as an edit with the reviewer app's approval.
     The base's cases are what the ratchet judges against, so changing the head's copy does
     not change what the PR must keep reporting.

   The budget's number (`xtask/expect-budget.txt`, ADR-0006) stays with the owner. The density's
   threshold and count, and the walk, stay in the core, which the ratchet does not vouch for, and
   have no owner (ADR-20261222-1353).

## Enforcement

- `xtask/src/ratchet/workspace_cases.rs`: the format (`files`, `cases`, `parse`), the observer
  (`observe`) and the judge (`judge`), called from `ratchet::observe` and `ratchet::judge_with`.
  Its tests:
  - `every_workspace_case_holds`: each firing case on `main` fires its rule under `main`'s
    tidy and each passing case does not, and the counting cases sit one step from the line;
  - `every_rule_in_a_rule_path_has_a_case_on_main`;
  - `the_head_must_report_each_firing_case`, `the_head_must_accept_each_passing_case`,
    `missing_inputs_are_recorded`,
    `cases_are_parsed_into_files`, `malformed_cases_are_refused`,
    `the_case_directory_is_read_strictly` and `cases_are_found_by_rule`.
- `RULE_PATHS` in `xtask/src/ratchet/scope.rs` and the owner-less lines of `.github/CODEOWNERS`,
  which the tests of `xtask/src/pull_request.rs` hold equal.
- `RULE_MODULES`, `rules_without_cases` and `new_rules_without_cases` in
  `xtask/src/ratchet/source.rs`.
- `corpus_fingerprint` in `xtask/src/ratchet/observations.rs`.
- `the_rule_paths_are_in_the_dialect` in `xtask/src/ratchet/dialect.rs` now covers the two
  modules.

## Consequences

- A change to how the budget counts `#[expect]`, to the snapshot drafts, to `rules-doc` or to
  `planned-task` no longer needs the maintainer when the ratchet proves it.
- `is_snapshot_draft` in `workspace.rs` decides a file's kind, which ADR-0022 counts as core.
  A head that widens it takes files away from their own rules, and the base's firing tidy
  fixtures, planted in the head tree, then miss their reports; one that narrows it misses
  `snapshot-draft`'s fixture.
- Known limits:
  - Only `expect-budget` has a passing case. A change that makes another workspace rule fire
    on a correct tree is not a loosening, and `workspace_is_tidy` finds one that fires on
    `main`'s tree.
  - A passing case also fails a change that only tightens, such as a budget that counts a new
    form of `#[expect]` that the case holds as a decoy. The judge runs the base's cases, so
    editing the head's copy does not help, and a finding fails even with an approval. Such a
    change takes two PRs: first one that takes the form out of the case (an edit, with the
    reviewer app's approval), then the change itself; or the admin bypass of ADR-0022.
  - The `planned-task` case shows only that the rule fires when no task names a planned mechanism.
    It cannot pin which files count as tasks, since the planned ids change with the registry. Every
    report of `planned-task` is at `docs/exec-plans/active`, line 0, so the case is one pair: a head
    that checks only some planned ids still passes it. Such a change rests on
    `planned_mechanisms_need_tasks`, a test in the PR's own file, and on the reviewer app's approval
    of the edit.
  - A case cannot hold a symbolic link, so no case shows that `rules-doc` reports a
    dangling link at `docs/RULES.md`. That rests on the unit test and the review too.
  - The cases are not disguised the way the tidy corpus disguises its fixtures' headers, so a
    head written to recognise a case could pass it. That needs code whose only purpose is to
    defeat the check (ADR-0022, point 4; ADR-20261202-1638).
  - Once `PLANNED` is empty, `planned-task` fires nowhere. The PR that removes its last row
    must delete the case too, or `every_workspace_case_holds` fails, and the ratchet
    reports that the head no longer fires the base's case. Retiring a rule already needs the
    admin bypass (ADR-0022).

## Alternatives considered

- **A case as a directory of real files.** rustfmt and the edit hook would format and check
  its Rust files, insta would find a `.snap.new`, a `Cargo.toml` in a case would be a build
  file, which makes every PR that adds one an edit (`class::BUILD_FILES`), and git cannot hold
  a nested `.git`. One text file per case avoids all of that, as `.fixture` files do for tidy.
- **Compare every rule's reports on a case,** as the tidy corpus does for a firing fixture.
  `planned-task` fires on almost every small tree, from the registry's `PLANNED` rows, so
  removing a planned row would fail unrelated cases.
- **Plant the cases in a copy of the head tree,** as end to end does. Workspace rules add up
  the whole tree, so the head's own `#[expect]` count and crates would change what a case
  reports.
- **Make `assertions.rs` a rule path as well.** Its threshold is a policy number (ADR-0004),
  like the budget's, and one case cannot pin every change to the count.

## Evidence

- Issue #54, filed by `nami-agent[bot]` during task issue-50 (the ratchet).
- The tests named under Enforcement, on this ADR's PR.
- `cargo xtask ratchet --no-review --no-mutants` with this ADR's branch as the base, on heads
  that each change one thing in `workspace.rs` and nothing else:

  | Head | Verdict |
  |---|---|
  | `check_expect_budget` returns no violation when the count is below the budget | fail (edit): `under.fires.fixture`, `expect-budget` at `xtask/expect-budget.txt:1` |
  | `expect_calls` no longer looks inside the nested groups of an attribute, such as `cfg_attr(..)` | fail (edit): `exact.passes.fixture`, the head reports `expect-budget` |
  | `crate_root` no longer counts `crates/<name>` as a crate | fail (edit): `one-function.fires.fixture`, three missing `assertion-density` reports |
  | a doc comment in `workspace.rs` reworded | no finding; class additive, `no verdict` only for the skipped mutation testing and review |
