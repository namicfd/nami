# ADR-20261202-0710: No blame ignore list

- Date: 2026-12-02
- Deciders: maintainer
- Summary: The repository has no `.git-blame-ignore-revs` and no other list of commits for
  `git blame` to skip. Whoever reads `git blame` looks past a reformat commit themselves, so a
  reformat needs no commit or PR of its own for blame's sake.

## Context

Task `rustfmt-nightly` reformatted the whole tree (#182) and added `.git-blame-ignore-revs`, so
that `git blame` could skip the reformat. Merges into `main` are squash-only, so the reformat's
own commit on the branch never reached `main`. The only commit to list was #182's squash
commit, which also held the formatter tooling and the fixes for eleven new lints. #216 listed it
and widened the file's rule from "layout and nothing else" to "tree-wide reformats". The CI
review blocked that as an undisclosed widening, because blame would then skip real code edits
too. A layout-only list would need every reformat to land as a PR that holds nothing else.

## Decision

1. **No blame ignore list.** The repository has no `.git-blame-ignore-revs`, and no other file
   or configuration that makes `git blame` skip commits. Whoever reads `git blame` looks past a
   reformat commit themselves (`git blame <commit>^ -- <file>`).
2. **No reformat is split out for blame.** A reformat needs no commit or PR of its own so that
   blame can skip it. This decides nothing about splitting a change for other reasons.

This is the maintainer's decision of 2026-12-02, recorded on #216
(https://github.com/namicfd/nami/pull/216#issuecomment-7337830476).

## Enforcement

Review: no check looks for the file. The planned `file-kind` rule (ADR-0033, point 10)
allow-lists the kinds of file in the tree, and its allow-list should leave this file out.

## Consequences

- `git blame` names a reformat commit for every line that the reformat moved. Readers step past
  it by hand.

## Alternatives considered

- **List the squash commit of each reformat PR** (#216). Rejected: a squash commit holds
  whatever else its PR changed, so blame skips real edits too.
- **Reformats as PRs of their own, listed after merge.** Rejected: an extra PR, review and queue
  run for every reformat, and a follow-up to list each one, for a convenience that readers can do
  without.

## Evidence

- #182 merged as `de87ebd`, with the reformat, its tooling and the lint fixes in one squash
  commit; `main` allows squash merges only.
- #216 and the CI review's blocking thread on it, which made the widening explicit.
