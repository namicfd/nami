# ADR-20261204-1631: Small, related issues share a PR

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-20261203-1940 (point 7: what "related" means for issues that share one PR, what
  the Summary names, and the approvals a bundle may wait for)
- Summary: Small issues may share one PR when they touch the same files or belong to the same
  subsystem or tool, such as the AI review, tidy, the ratchet or the task commands
  (`cargo xtask task`). The Summary names what they share, the PR says `Fixes #<n>` for each,
  and no fix waits there for an approval that it would not have needed on its own.

## Context

On 2026-12-03 the maintainer said about bundling, as relayed by their supervisor session: "I
think we should be pragmatic. if the changes are small and somewhat related, I think it should
be ok to merge tasks". ADR-20261203-1940's Context quotes those words, but its point 7 wrote
the rule more strictly: "Related means that they touch the same files or the same part of the
code."

The CI reviewer read "the same part of the code" narrowly. PR #420 bundles #124, which changes
the review-pr skill (`.claude/skills/review-pr/`), with #419, which changes
`xtask/src/review.rs`, the program that gathers the CI review's context, with the skill's
`ci.md` as the lead's prompt. Both are the AI review's tooling, but they share no file, so the
reviewer blocked the bundle, and a code owner had to settle it with a comment on the thread.

On 2026-12-04 the maintainer asked, through their proxy, for point 7 to match their words:
small and related changes may share one PR, with a test that the reviewer can apply.

## Decision

1. **Small, related issues may share one PR** (amends ADR-20261203-1940 point 7, its second
   sentence, "Related means that they touch the same files or the same part of the code").
   Issues are related when either holds:
   - their fixes touch the same files; or
   - their fixes belong to the same subsystem or tool, for example the AI review
     (`.claude/skills/review-pr/`, `xtask/src/review.rs`, `.github/workflows/review.yml`),
     tidy, the ratchet, the task commands (`cargo xtask task`), or one module of a crate.
     The grain is one tool or one module: a whole crate, all of `xtask` or "the tooling" is
     too coarse.

   They share a PR only when all of these hold too:
   - each fix is small, and the whole PR still reads in one sitting;
   - the PR says `Fixes #<n>` for each issue, and its Summary names each, what fixes it, and
     the files or the subsystem or tool that they share;
   - no fix waits in the bundle for an approval that it would not have needed in a PR of its
     own: for example, an issue whose fix would merge on the `ratchet`'s proof is not bundled
     with one that touches a protected path.

   So this replaces point 7's second sentence, adds what the issues share to what its third
   sentence asks the Summary to name, and adds the condition on approvals, as point 6 asks of
   merged tasks. The rest of point 7 holds unchanged: how the issues are claimed and
   released, that a plan task's PR may fix a related issue within the task's `owner_paths`,
   and that a merge-queue failure or an issue with `needs-decision` is never bundled.

## Enforcement

- Review only, as for point 7 before: whether issues are small and related stays a
  judgement. The reviewer's prompts apply the test of point 1: `.claude/skills/review-pr/ci.md`
  for the CI review and `.claude/skills/review-pr/SKILL.md` for the local one. Everything else
  that ADR-20261203-1940's Enforcement names for point 7 (`fixes.md`, `task ready` and `claim`,
  `pr-body`) is unchanged.
- `AGENTS.md`, `docs/exec-plans/README.md` ("Issues") and the `chief-of-staff` skill state the
  test where they restate point 7: what related means, that the Summary names what the issues
  share, and the condition on approvals.

## Consequences

- Small fixes to one tool, such as #124 and #419, go in one PR without an extra code owner's
  comment on the bundle. Each still needs the approvals that its paths need: both of those
  touch protected paths, so that PR still waits for the code owner's approval.
- A bundle that spans files can be larger than one that shares a file. The one-sitting limit
  and the Summary's named subsystem are what keep it reviewable; a reviewer who cannot read it
  in one sitting blocks it.
- Same files is a concrete test; "subsystem or tool" is a judgement, which point 1's examples
  and grain bound.

## Alternatives considered

- **Keep "the same files or the same part of the code".** The reviewer reads it as "the same
  files", so related fixes to one tool need a code owner's comment, the cost this ADR removes.
- **Allow any small issues to share a PR.** The maintainer asked for "somewhat related", and an
  unrelated bundle is harder to review and to revert.
- **Let a code owner's comment settle each case.** That is the status quo for #420: one
  approval-like step per bundle, for a question the rule can answer.

## Evidence

- The maintainer's words of 2026-12-03, as relayed by their supervisor session, quoted in
  Context and in ADR-20261203-1940's Context.
- PR #420 (#124 with #419): blocked by the CI reviewer for sharing no file, settled by a code
  owner's comment.
- The maintainer's request of 2026-12-04, relayed by their proxy.
