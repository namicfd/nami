# ADR-20261222-1352: ADRs are edited in place

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-0000 (point 4: the freeze), ADR-0020 ("When an ADR is needed": what a change that
  reverses or narrows a decision needs), ADR-20261129-0742 (point 2's last sentence, the last item
  of its Enforcement and the second known gap: no edits after acceptance), ADR-20261129-1613 (the
  Summary's last sentence, points 3 and 7, and the last sentence of point 4), ADR-20261202-1638
  (point 3: why a known limit does not go into an ADR on `main`), ADR-0021 (the freeze of its
  point 6), and ADR-20261129-1613 again (point 2: the ADR that a withdrawn decision needs, waived
  for one pull request by point 8)
- Summary: An ADR on `main` is edited in place, so that its text says what binds. Each edit, but
  for the three kinds that point 3 exempts, adds the header line `- Changed: YYYY-MM-DD,
  #<pull request>, ruled by <who>: <what changed>`. A new ADR is only for a new decision. A
  policy ADR still waits for the code owner, and a technical ADR still never amends one.
- Changed: 2026-12-22, #1103, ruled by the maintainer: new point 8 and point 1's exception, one pull
  request deletes ADRs

## Context

ADR-0000 point 4 and ADR-20261129-1613 point 3 froze every ADR on `main`: it changed only through
a new ADR that amended or superseded it. So each correction, however small, became an ADR of its
own, with six sections, and the old text went on saying what no longer held. Many of the later
ADRs decide nothing: they say "Read X as Y" about an older one. A reader who wants to know what
one ADR says today has to read every ADR that amends it, and `cargo xtask adr index` prints
summaries that are no longer true.

The maintainer ruled on 2026-12-22, as part of a simplification of the process: ADRs can be
edited in place, and a new ADR is only for a new decision.

## Decision

1. **An ADR on `main` is edited in place** when what it says no longer holds or its decision
   changes. The edit rewrites the text so that the ADR reads true from top to bottom, its Summary
   included, and gives the reason where a reader needs it. It leaves no "read X as Y" and no
   account of the old text: git keeps that. An ADR is not deleted: one whose decision is replaced
   or withdrawn is superseded, as ADR-20261129-1613 point 2 says. Point 8 makes the one exception.
2. **A new ADR is only for a new decision,** one that no ADR on `main` has made. If it also
   changes a part of an older ADR, its `- Amends:` line names that part, as before, or the same
   pull request edits the part in place.
3. **Each edit in place adds one line to the ADR's header,** after the other items, the newest
   last: `- Changed: YYYY-MM-DD, #<pull request>, ruled by <who>: <what changed>`.
   - The date is the UTC date of the edit. The number is that of the pull request that makes
     it, which exists once its draft is open. One pull request adds one line per ADR.
   - Who ruled is `the maintainer` for every policy ADR, since their approval of the pull
     request decides it. For a technical ADR it is `the maintainer` if they ruled on the
     change, with the pull request saying where, and otherwise `the review`, whose approval
     merges it.
   - What changed is a few words that name the point or section. It may go on in indented
     lines.
   - Three edits need no line: a `- Status: Superseded by ADR-<id>` line; a repaired link or
     citation that leaves the meaning as it was, such as a link to a file that moved; and a
     mechanical change that is applied to every ADR and recorded in the ADR that makes it.
     The freeze allowed these too, but for the citation. A citation that changes what binds,
     such as a new ADR in an `- Amends:` line or a rule that now rests on another ADR, needs
     the line.
4. **Who approves does not change.** `docs/design/` stays code-owned, so an edit of a policy
   ADR, a correction of fact included, waits for the code owner. An edit of a technical ADR
   merges like any change (ADR-20261129-0742).
5. **A technical ADR still never amends or supersedes a policy ADR,** by an `- Amends:` line, a
   `Superseded by` line or an edit of its own text that contradicts one. An edit that gives a
   technical ADR policy is as misfiled as a new technical ADR that decides policy.
6. **Where a text asks for an ADR before a change, an edit in place answers it too.** That holds
   for ADR-0020 ("A change that reverses or narrows an earlier decision needs an ADR"), for
   ADR-20261129-1613 point 7, and for every ADR, comment and message that asks for "a new ADR" or
   "a policy ADR": the change edits the policy ADR that holds the decision, or adds one if none
   does. Either way the pull request changes a file in `docs/design/`, so the code owner decides
   it.
7. **Known limits still do not go into an ADR on `main`.** ADR-20261202-1638 point 3 gave the
   freeze as the reason. The reason now is that a limit is a fact about the code: it belongs in
   the check's module doc, next to what it describes.
8. **Pull request #1103, and no other, deletes ADRs.** The maintainer's work order of 2026-12-22
   asked for this one job. An ADR that decides nothing of its own is folded into the ADRs that it
   corrects, by edits in place, and deleted; one whose decision was wholly replaced, or whose
   subject is gone, is deleted too. For that pull request this waives ADR-20261129-1613, point 2,
   which asks for an ADR when a decision is withdrawn, and keeps a replaced one with its
   `Superseded by` line. An ADR that still decides something that no other ADR holds stays. The
   pull request repairs every citation of what it deletes, and its description names each deleted
   ADR with where its text went, or why it was dead. No deleted ID is used again.

## Enforcement

- **Tidy, `adr-changed`** (source rule, so the edit hook too): a `Changed` line has the form of
  point 3, with a date that exists, and stands in the header.
- **CODEOWNERS** on `docs/design/`: the code owner approves each change to a policy ADR
  (points 4 and 6).
- **Tidy, `adr-kind`:** a technical ADR whose `- Amends` line names a policy ADR outside
  parentheses, or that supersedes one, is reported (point 5).
- **The AI review,** in CI (`.claude/skills/review-pr/ci.md`) and locally (the `review-pr` skill),
  reads each ADR that a pull request changes. It blocks an edit without its `Changed` line, one
  whose line is not true, one that leaves the ADR contradicting itself, one that gives a technical
  ADR policy or contradicts a policy ADR, and the deletion of an ADR (points 1, 3 and 5). Where an
  ADR allows a pull request to delete some, by its number as point 8 does, it blocks instead when
  a deleted ADR still decides something that no other ADR holds, or when folded text is missing
  from its target. For a technical ADR, this review is the only check of these.
- **Tidy, `adr-reference`:** a citation of a deleted ADR is reported, in every file of the tree
  that tidy reads (point 8). The code owner's approval of #1103 decides its deletions. Its own
  reviews follow the prompts of its base commit, which block every deletion.
- **Points 2 and 7 have no check.** The reviewers' prompts state point 2, but a new ADR that only
  corrects an older one does not block.

## Consequences

- What an ADR says is what binds. A correction is a small edit and one header line, not a new
  document.
- ADR-0000 point 4 keeps its text for now, which still says that an ADR is frozen: it is a
  candidate for an edit in place.
- A reader who follows an old commit message or pull request to an ADR that #1103 deleted finds
  it in git, not in the tree.
- ADRs that already amend older ones stay in force.
- Two pull requests that edit the same ADR can conflict, which two new ADRs never did. Git
  shows the conflict, and the second one rebases.

### Known gaps

- **No check sees an edit without its line.** Tidy reads one tree, and this needs the text on
  `main` too. Review is the check.
- **Tidy does not check that the line is true:** neither the pull request's number nor who
  ruled.

## Alternatives considered

- **Keep the freeze.** Rejected by the maintainer: it keeps the history in the tree, where git
  already keeps it, at the price of texts that say what no longer holds.
- **Edits without a `Changed` line, with git blame as the record.** Rejected: a reader of the
  file would not see that a decision changed, or who ruled on it.
- **A check that compares each ADR with `main` and asks for the line.** Not built: it is more
  machinery than a missing line is worth, and nothing has shown that review misses one.
- **A `## Changes` section at the end.** Rejected: the header holds the other facts about the
  ADR, and a section would be one more to keep in order.

## Evidence

- The maintainer's ruling of 2026-12-22, given in their work order for the simplification; the
  code owner's approval of this ADR is the decision that puts it in force
  (ADR-20261129-1613, point 1).
- At least 35 of the ADRs written between ADR-20261129-1613 and this one name the freeze, in
  their Context or among their alternatives, as the reason why they do not edit an older ADR.
  Counted on 2026-12-22, by reading the matches of a search for its usual wordings ("changes
  only through a new ADR", "on `main` is not edited", "Edit … in place").
- When this ADR was written, 34 ADRs decided nothing of their own or were dead. #1103 deleted
  them.
