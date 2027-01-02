# ADR-20261222-1448: An open review is pending on a pull request, and a listed cut passes with a code owner's approval

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-0022 (point 2, what each class needs; point 3, output, exit codes and what an
  approval settles; point 5, "After a review"; point 6, when the gate fails; point 8, a
  deliberate loosening; Enforcement; Consequences), ADR-0020 (point 4, the base gate; point 5;
  Enforcement; Consequences), ADR-20261204-1253 (point 3, "and the admin bypass"; point 6, a
  snapshot written with `--loosen`), ADR-20261217-1032 (Summary, Enforcement and Consequences:
  the count that `base gate` made), ADR-20261222-1353 (point 1: one path more; Consequences: the
  ratchet on a mixed pull request). And the mentions that "Elsewhere" below calls of their time,
  of ADR-0018, ADR-20261129-2029, ADR-20261201-1517, ADR-20261202-0631, ADR-20261203-0937,
  ADR-20261204-0428, ADR-20261204-1111, ADR-20261205-1214, ADR-20261207-0230 and
  ADR-20261217-0159
- Summary: Supersedes ADR-20261129-2041. On a pull request, `ratchet` passes as `review pending`
  when only a review or an approval is missing, and the merge group enforces it. A deliberate
  loosening merges with a code owner's approval of the exact head when the pull request's policy
  ADR lists exactly the cuts that the ratchet finds, not with the admin bypass. `base gate` and
  `ratchet-review.yml` are gone, and `EXECUTABLES` has a file of its own that a code owner owns.
- Changed: 2027-01-02, #1411, ruled by the maintainer: "How the amended ADRs read now" and Amends,
  point 4 of ADR-0020 is now about the ratchet, and ADR-20261205-0442 no longer names `base gate`

## Context

The maintainer ruled on 2026-12-22 on a list of simplifications. This is the one about the
ratchet. The ruling keeps its proof engine and changes what a review or an approval means to it.

- **A red check that no fix can turn green.** Until now `ratchet` failed on a pull request while
  the reviewer app's thread was open or an edit was not yet approved. That is the normal state
  of a pull request under review, so red said nothing, and a real finding looked the same. A
  second workflow, `ratchet-review.yml`, ran the judge again after each review to turn the
  check green.
- **A deliberate loosening could only merge past every check.** ADR-0022, point 8, sent it to
  the ruleset's admin bypass, which skips the merge queue and all required checks with it. So
  the one kind of change that loosens a rule was the one that nothing compared with what its
  ADR said.
- **`base gate` caught edits to two lists.** All 16 of its failures in 442 runs were edits to
  `xtask/expect-budget.txt` or to `EXECUTABLES` in `xtask/src/tidy.rs`. It was never a required
  check. An owner on the two files does the same work.

## Decision

1. **Review pending is not red.** In a `pull_request` run, what only a review or an approval can
   settle is a note, the check passes, and its verdict line says `ratchet: review pending`:
   - a standing request for changes by the reviewer app, or a thread it opened that is not
     resolved as ADR-0022, point 6, asks;
   - an edit to rule code that neither the reviewer app nor a code owner has approved, and a
     build file in a rule path that no code owner has approved;
   - a form the ratchet refuses, such as a symbolic link or a file outside the dialect, that no
     code owner has approved (ADR-0022, point 3, "Until a code owner approves the head commit");
   - a listed cut that no code owner has approved (point 2).

   Every other finding stays red there, and so does missing evidence, whoever approved. In a
   merge group the judge reads the reviews again and enforces all of it, as before. A local run
   enforces it too, unless `--review-pending` is given; `--no-review`, on a change to the rule
   paths, still ends in no verdict at best. No review starts a run of `ratchet` any more.
2. **A listed cut passes with a code owner's approval.** A pull request that loosens a rule on
   purpose lists every cut in its policy ADR, in a fenced block whose opening line is three
   backticks and `ratchet-cuts` at the first column, one cut a line. Blank lines and lines that
   start with `#` do not count. The ratchet's summary prints the lines to copy, such as:

       tidy rule snapshot-draft: removed
       lint nami_unbounded_for: removed
       tidy rule direct-libm: not reported on xtask/fixtures/tidy/direct-libm.fires.fixture:3

   - **The list and the findings match exactly.** A loosening that is not listed fails, approved
     or not. So does a listed line that the ratchet does not find. A removed rule or lint is one
     line, which stands for every report of it and for no report of another rule. Every other
     loosening is a line of its own: a ban that loses a name and is allowed in more places is two.
   - **A line leaves out where a case was planted,** because the ratchet draws the paths again for
     each head commit. So `not reported on <fixture>:<line>` covers the loss at any path. The
     summary's block "The findings behind them" gives the paths of this head.
   - **The approval is a code owner's, of the exact head commit.** The reviewer app's is not
     enough, and neither is a review that CODEOWNERS will still ask for.
   - **Missing evidence is never settled,** as before. Lists that cannot be read are missing
     evidence, so a policy ADR that is a symbolic link stays red whoever approved.
   - **Only a loosening can be listed.** A rule without a case, a rule that fires on correct
     code, a UI case that its library does not reproduce and an open review are findings that no
     list lifts.
   - **Only new lines count:** those that `docs/design/` holds more often in the head than in the
     base. The list of a merged ADR allows nothing again.

   The list is in the tree and not in the description, because an edit of the description does
   not dismiss an approval. The admin bypass is no longer the way to merge a loosening that the
   ratchet can name.
3. **`base gate` is gone.** `EXECUTABLES` moves to `xtask/src/tidy/executables.rs`, and CODEOWNERS
   names that file and keeps owning `xtask/expect-budget.txt`. The file needs its own line, since
   ADR-20261222-1353 leaves the rest of tidy's code without an owner.
4. **`ratchet-review.yml` is gone,** and with it what existed because two workflows reported
   `ratchet`: the 90 days that the observations were kept, and the second workflow file that
   `cargo xtask runs` accepted for that check. The reviewer app still resolves the threads that
   a head fixes before it submits its review.
5. **The proof does not change.** Every comparison of ADR-0022, point 3, and ADR-20261204-1253
   runs as before, on the same cases and placements. One reports more: a ban that is looser in
   several ways gives a finding for each, where it gave one for the first.

**What this loosens,** in plain words:

- `ratchet`, a required check, is green on a pull request whose review is open. Such a pull
  request can enter the merge queue, and the merge group's `ratchet` is what stops it there.
- A finding that shows a loosening can be lifted by a list and a code owner's approval. Before,
  only the admin bypass did that, which lifted every other check as well.
- Nothing runs `main`'s tidy on a pull request's tree any more. The pull request's own tidy still
  holds each row of `xtask/expect-budget.txt` equal to the suppressions of its file
  (`expect-listed`) and asks each cargo-gamma directive for a reason (`gamma-reason`). That a
  rise is allowed at all is for the code owner, who approves the budget file, and the AI review.
- With ADR-20261222-1353, which takes the owner off tidy's walk and allow-lists in
  `xtask/src/tidy.rs`, a pull request that loosens one of them and breaks its rule in the same
  change is no longer shown red by `base gate`. What is left is the reviewer app's review, and the
  policy ADR that a loosening needs.

**How the amended ADRs read now.**

- **ADR-0022.** Point 2: an edit without the approval is `review pending` on a pull request, and
  no verdict in a merge group. Point 3: exit code 0 includes `review pending`; "with any finding,
  the verdict fails, even with the owner's approval" holds for every finding but a loosening that
  is listed as point 2 here says; a listed cut without its approval joins what an approval
  settles, and only the approval itself settles it. Point 5: "After a review" is void. Point 6:
  the gate's conditions stand, and are enforced in the merge group. Point 8: a deliberate
  loosening, approved with an ADR, merges as point 2 here says.
- **ADR-0020.** Point 4 and its row in Enforcement are about `ratchet`, not `base gate`. In
  point 5, the signal is the ratchet's list of cuts, or `Rule changes`.
- **ADR-20261204-1253.** Point 3: a deliberate loosening needs an ADR that lists it and the code
  owner's approval. Point 6: a snapshot written with `--loosen` fails in CI unless its cuts are
  listed.
- **ADR-20261217-1032.** Its three points stand. Its Enforcement for the count is now the pull
  request's own tidy, `expect-listed` and `gamma-reason`; for a rise of another row, the code
  owner's approval of `xtask/expect-budget.txt` and the AI review. Tidy's policy mode, which made
  the count against `main`, stays in the tree with its tests, and no workflow runs it.
- **ADR-20261222-1353.** Point 1 also has `xtask/src/tidy/executables.rs`. In Consequences, the
  ratchet's "no verdict" on a mixed pull request is `review pending` until the merge group.
- **Elsewhere,** a mention of `base gate`, of `ratchet-review.yml`, or of the admin bypass for a
  loosening that the ratchet names, is of its time: ADR-0018 (point 8), ADR-20261129-2029,
  ADR-20261201-1517, ADR-20261202-0631, ADR-20261203-0937, ADR-20261204-0428, ADR-20261204-1111,
  ADR-20261205-1214, ADR-20261207-0230 and ADR-20261217-0159. The runner tables and the moves to
  Bazel that name the two jobs lose those entries.

## Enforcement

- Point 1: `.github/workflows/guardrails.yml` passes `--review-pending` to the judge only when the
  event is `pull_request`, which `the_ratchet_leaves_reviews_pending_only_on_a_pull_request`
  (`xtask/tests/workflows.rs`) pins. `ratchet::deferred` sorts what is pending from what is not.
  `an_open_review_is_pending_on_a_pull_request_and_enforced_in_a_merge_group`
  (`xtask/tests/ratchet.rs`) judges one tree both ways.
- Point 2: the step `Cuts` of `ratchet::STEPS` (`xtask/src/ratchet/cuts.rs`), which the
  fault-injection test of ADR-0022 covers like every step. In `xtask/tests/ratchet.rs`:
  `a_listed_cut_needs_a_code_owner_s_approval_of_the_head` (approved, not approved, approved on
  an older head, and by the reviewer app only), `a_review_to_come_does_not_settle_a_listed_cut`,
  `an_unlisted_cut_fails_whoever_approved`, `each_loosening_of_a_ban_is_a_line_of_its_own`,
  `a_list_that_names_too_much_fails` and `a_listed_cut_without_evidence_is_no_verdict`.
- Point 2, that the ADR says why each cut is right: the code owner's review.
- Point 3: `.github/CODEOWNERS`, whose owner of the file
  `real_codeowners_protects_the_documented_paths` (`xtask/src/pull_request.rs`) checks, and tidy's
  `executable`, which reads the list.
- Point 4: `only_the_reporters_define_a_job_of_a_required_check` (`xtask/src/runs.rs`) fails when
  a second workflow defines a job named after a required check.
- Point 5: the existing tests of the ratchet, whose expected findings this change leaves alone.

## Consequences

- A red `ratchet` on a pull request means that something has to be fixed or run again.
- An approval no longer changes the check on the pull request by itself: the line keeps saying
  `review pending` until the next push or a re-run. The merge group reads the reviews as they are
  then.
- A pull request that is queued too early fails in the merge group and leaves the queue. The
  ruleset's approval of the last push and its rule on open conversations stop most of these
  before the queue. `queue.yml` files an issue for one that does fail there, as for any failure
  (ADR-0021, point 6). The issue advises a rebase, but what is missing is the approval, or an
  answer to the review.
- A push dismisses an approval, and a listed cut needs one of the new head. So the last push
  comes before the ask.
- A retired rule costs its pull request one line in the ADR for each removed id, and one for each
  report of another rule that is lost with it. A rule with a `check_*` call of its own, such as
  `check_float_equality` in `xtask/src/tidy/rust_source.rs`, also needs the line
  `<module>: <function> no longer calls <call>`: its subject is the module, not the rule, so
  `removed` does not stand for it.
- Known gap: the placements are drawn again for each head commit. A rule narrowed only at paths
  that few placements reach may be found on one head and not on the next, and the list then fails
  on one of them. The committed snapshots name such a cut each time only if it shows at one of
  their fixed paths.
- Known gap: the passing case of `doc-tag` tags `line-length`, `direct-libm` and `nami_recursion`,
  so removing one of these makes `doc-tag` fire on that case of `main`, which no list lifts. An
  earlier pull request, an edit, first makes the case tag something that stays.
- Known gap: the pull request that brings this change is judged by `main`'s ratchet, which knows
  neither the option nor the lists. Both work from the next pull request on.

## Alternatives considered

- **Keep the red and re-run the judge after each review.** Lost: it needs the second workflow, and
  a red that means "wait" hides one that means "fix".
- **Leave the reviews to the ruleset, also in the merge group.** Lost: the ruleset does not know
  the reviewer app, or that an edit needs its approval of the head commit.
- **List the cuts in the description.** Lost: an edit there dismisses no approval.
- **A list per rule instead of per finding, such as "line-length may loosen".** Lost: an approval
  would then cover loosenings of that rule that nobody named.
- **A list file beside the ADR.** Lost: tidy allows only ADRs in `docs/design/`, and the reason
  for a cut belongs next to its line.
- **Accept a listed line that the ratchet does not find.** Lost: a list that names too much shows
  a wrong idea of what the change does, and the approver relies on it.
- **Keep `base gate` as advice.** Lost: its failures were all edits to two files that an owner
  covers.

## Evidence

- The maintainer's ruling of 2026-12-22, relayed to the author by the project's PM session in a
  work order (its line 8) that is not in the repository. The code owner's approval of this pull
  request confirms it.
- `base gate`: 16 failures in 442 runs, counted for that work order.
- A trial on 2026-12-22: a head that removes `line-length`, `snapshot-draft` and
  `nami_unbounded_for`, judged by this ratchet with the real tools, gave 137 findings. 136 of them
  are the three lines `removed`; the other is the one of `doc-tag` above.
- The ruleset of `main`, read on 2026-12-22 with `gh api`: the required checks are `lints (UI
  tests)`, `gate`, `ratchet`, `test integrity` and `bare metal`. No workflow is triggered by
  `ratchet-review.yml`, and no required check is `base gate`.
