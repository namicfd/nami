# ADR-20261215-1734: Equivalent mutants take reasoned skips

- Date: 2026-12-15
- Deciders: maintainer
- Amends: ADR-20261204-1926 (point 10: deleting dead or redundant code is a second answer to an
  equivalent mutant, beside a reasoned directive)
- Summary: An equivalent mutant is answered by a reasoned `gamma::skip` listed in the PR, or by
  deleting the code that holds it if that code is dead or redundant, never by reshaping live code
  only so the mutant disappears; an unreachable `?` keeps its `?` and takes a skip, not an
  `expect`. A pull request that answers survivors may raise `xtask/expect-budget.txt` by exactly
  the reasoned skips it adds. A mutant that is shown to hang, because it does not end or runs far
  longer, past the time limit, takes a reasoned skip too, but not one that ends and fails a test
  when it gets more time.
- Changed: 2026-12-22, #1103, ruled by the maintainer: point 4, which pull requests the budget raise
  covers
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement of point 4, the expect budget
  has a line of its own in CODEOWNERS (ADR-20261222-1353)
- Changed: 2026-12-24, #1273, ruled by the maintainer: point 6, which loosens what a skip may
  answer: a mutant that is shown to hang, because it does not end or runs far longer, takes a
  reasoned skip, but not one that ends and fails a test when it gets more time
- Changed: 2026-12-25, #1310, ruled by the maintainer: Consequences, any other raise needs the
  code owner's approval, which their approver may give (ADR-0033, point 7)

## Context

The nightly cargo-gamma shards fail on any mutant that survives (ADR-20261204-1926, point 7).
Some survivors are equivalent: no input tells the mutant from the original, so no test can
kill it. Point 10 of that ADR answers such a mutant with a `// #[gamma::skip(..)]` directive
that gives a reason, counts in the suppression budget and is listed in the PR, and its
Alternatives reject leaving a rewrite as the only answer.

Pull request #812 (#509, the merge-queue tooling) first answered its equivalent mutants by
rewriting the code: `steps_of_list` looped over `list.bytes()` in place of `0..list.len()`, and
two `?` whose error cannot happen became `expect`s. The behaviour stayed, but the mutation site
was gone, and the CI review blocked each rewrite as a possible guardrail evasion
(ADR-20261202-1638). The issues #817, #818 and #819 held mutants of the same kind. Answering them
with skips raises the budget, which only a human may do (ADR-0006).

## Decision

1. **Dead or redundant code may be deleted.** When the code that holds an equivalent mutant
   is a check that can never fail, a value that is never read or an assertion that another
   one already makes, deleting it is one answer, and the behaviour stays.
2. **Live code is not reshaped only so that a mutant disappears.** Code that does work keeps
   its form, and its equivalent mutant gets a `gamma::skip` that names the mutators and gives
   a true reason, listed in the PR description (ADR-20261204-1926, point 10). A change to live
   code needs a reason of its own, such as a behaviour it fixes, stated in the PR.
3. **An unreachable `?` stays a `?`.** An error that earlier code has already ruled out keeps
   its `?`, with a `try.propagate_to_unwrap` skip whose reason names what rules it out. It
   does not become an `expect`: that is the reshape of point 2.
4. **A scoped budget raise.** Pull request #812, and the pull requests that fix the issues #817,
   #818 and #819, may each raise `xtask/expect-budget.txt`, its total and its rows, by exactly the
   reasoned skips that they add under points 2 and 3, in the same PR, each skip listed under Rule
   changes with its reason. #812's raise is 4, from 98 to 102. ADR-20261217-1032 gives every pull
   request that fixes nightly survivors the same. Any raise but these and point 6's goes to the
   maintainer.
5. **Merged pull requests stay as they are,** also those that reshaped code for a mutant.
6. **A mutant that is shown to hang, because it does not end or runs far longer, takes a reasoned
   skip, but not one that ends and fails a test when it gets more time.** This loosens what a skip
   may answer, since such a mutant is not equivalent. It is shown to hang when its run reaches the
   time limit on a machine that is not overloaded, and the reason says why it does not end or runs
   far longer. One that ends and fails a test when it gets more time is not such a mutant. The
   `gamma::skip` names the mutator and gives that reason. It counts in `xtask/expect-budget.txt`,
   which the pull request may raise by exactly the skips added, and it is listed under Rule changes,
   like the skips of point 4. A timeout without such a skip still fails the nightly.

The maintainer decided points 1, 2, 3 and 5 in a code-owner comment on pull request #812 on
2026-12-15 (<https://github.com/namicfd/nami/pull/812#issuecomment-7739312645>, option (c)), and
point 4 in another on the same day
(<https://github.com/namicfd/nami/pull/812#issuecomment-7743915972>). Point 4 first named #812,
#817, #818 and #819 as pull requests, but the last three are issues; the pull request that recorded
the reading of point 4, #885, asked a code owner to confirm it. ADR-20261204-1501 is the precedent:
a budget raise that the maintainer approved for named suppressions only.

The maintainer decided point 6 on 2026-12-24, in a comment by the code owner `cxkoda` on issue #1242
(<https://github.com/namicfd/nami/issues/1242>), through their Chief of Staff.

## Enforcement

- Points 1 to 3: review. The AI review and the code owner judge whether a change to live code
  has a reason of its own; no check can tell a reshape from a fix.
- Point 4: tidy's `expect-budget` and `expect-listed` rules hold the total and each file's row
  equal to the suppressions in the tree, so a skip without its raise, or a raise without its
  skip, fails `just check`. CODEOWNERS has a line for `xtask/expect-budget.txt`, so a
  raise goes to the code owner, who checks that it matches the listed skips.
- Point 5: none needed; no check reopens merged code.
- Point 6: the count as for point 4. Review judges whether the run reached the limit on a machine
  that is not overloaded, whether the reason says truly why it does not end or runs far longer, and
  whether it would end and fail a test with more time, which excludes it. No check can tell these
  apart.

## Consequences

- An equivalent mutant costs a place in the budget unless its code is dead. The budget grows
  with such skips, and each one is reviewed with its reason.
- The code keeps the form its authors chose; a reader sees the skip and its reason where the
  mutant would be.
- A mutant skipped under point 6 is not run again: if a later change made it end, nothing would
  report that.
- A raise beyond the pull requests of points 4 and 6 still waits for the code owner.

## Alternatives considered

- **Rewrite live code so that the mutant has no site.** Rejected: it hides the mutant from
  the gate without a reason anyone reviews, and it is the route the CI review blocked.
- **Turn an unreachable `?` into an `expect`.** Rejected: it is such a rewrite, and a later
  change that makes the error reachable would panic instead of returning it.
- **Ask the maintainer for each raise.** Not chosen for the pull requests of point 4: their skips
  are of one kind under one ruling, and each is listed with its reason for review.

## Evidence

- Pull request #812: the CI review's blocking threads on the rewrites in `steps_of_list`,
  `check_clashes` and `file_failure`, and on the budget raise
  (<https://github.com/namicfd/nami/pull/812#discussion_r4933762174>).
- `cargo gamma list mutants` marks exactly the five mutants of #812's four directives as
  suppressed, and a targeted run kills the rest of `steps_of_list`'s mutants.
