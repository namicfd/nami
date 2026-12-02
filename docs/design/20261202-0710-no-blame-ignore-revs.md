# ADR-20261202-0710: No blame ignore list; reformats need no special handling

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0033 (Consequences: a pin bump that reformats lands as its own PR)
- Summary: The repository has no `.git-blame-ignore-revs` and no other list of commits for
  `git blame` to skip. A reformat lands like any other change: in the PR whose change causes it,
  with no commit or PR of its own.

## Context

Task `rustfmt-nightly` reformatted the whole tree (#182) and added `.git-blame-ignore-revs`, so
that `git blame` could skip the reformat. Merges into `main` are squash-only, so the reformat's
own commit on the branch never reached `main`. The only commit to list was #182's squash
commit, which also held the formatter tooling and the fixes for eleven new lints. #216 listed it
and widened the file's rule from "layout and nothing else" to "tree-wide reformats". The CI
review blocked that as an undisclosed widening, because blame would then skip real code edits
too.

Keeping a layout-only list would need every reformat to land as a PR of its own, holding the
reformat only. That rule existed only to serve the list, and it would cost an extra PR, an extra
review and an extra queue run for every formatter change.

## Decision

1. **No blame ignore list.** The repository has no `.git-blame-ignore-revs`, and no other file
   or configuration that makes `git blame` skip commits. Whoever reads `git blame` looks past a
   reformat commit themselves (`git blame <commit>^ -- <file>`).
2. **Reformats need no special handling.** A reformat lands in the PR whose change causes it,
   such as a bump of the pinned nightly or a new `rustfmt.toml` option. It needs no commit or PR
   of its own. This replaces the sentence of ADR-0033's Consequences that a pin bump that
   reformats "lands as its own PR".

This is the maintainer's decision of 2026-12-02, recorded on #216
(https://github.com/namicfd/nami/pull/216#issuecomment-7337830476).

## Enforcement

Review: no check looks for the file. The planned `file-kind` rule (ADR-0033, point 10)
allow-lists the kinds of file in the tree, and its allow-list should leave this file out.

## Consequences

- `git blame` names a reformat commit for every line that the reformat moved. Readers step past
  it by hand.
- A formatter change merges in one PR, with the change that causes it.

## Alternatives considered

- **List the squash commit of each reformat PR** (#216). Rejected: a squash commit holds
  whatever else its PR changed, so blame skips real edits too.
- **Reformats as PRs of their own, listed after merge.** Rejected: an extra PR, review and queue
  run for every formatter change, and a follow-up to list each one, for a convenience that
  readers can do without.

## Evidence

- #182 merged as `de87ebd`, with the reformat and about 300 lines of tooling and lint fixes in
  one squash commit; `main` allows squash merges only.
- #216 and the CI review's blocking thread on it, which made the widening explicit.
