# ADR-20261203-2250: Four more reads of a trusted issue's text check who edited it last

- Date: 2026-12-03
- Deciders: maintainer
- Amends: ADR-20261203-2138 (the first bullet under "No mechanism" in Enforcement)
- Summary: The CI review's issue descriptions, `issue file`'s duplicate list, `queue failed`
  and the queue-failure sibling holds believe a trusted author's title, body or comment only
  while its author or a code owner changed it last and it is still the text that was read, as
  `issue show`, `task ready` and `task claim` do; when the edits cannot be read, they believe
  none of it.
- Changed: 2026-12-23, #1122, ruled by the maintainer: the Context drops the freeze of ADRs, which
  ADR-20261222-1352 ended

## Context

ADR-20261203-2138 made `issue show`, `task ready` and `task claim` refuse an issue whose title
or body anyone but its author or a code owner changed last, or that changed after it was read,
and leave out a comment edited that way. Its Enforcement section lists four other reads of the
same text as having no mechanism: the CI review's descriptions of follow-up issues and
`issue file`'s duplicate list, which print a title (#352), and the CI review's decision history
and the queue-failure titles that `queue failed` and the sibling holds read (#361). Anyone with
`issues: write` could steer the model or an agent through them, or make a queue failure read
as filed.

## Decision

1. **The four reads check edits as ADR-20261203-2138 points 1 and 3 say:** the edits are read
   after the text, and vouch only for the text that was read.
   - The CI review does not describe an issue that the title or description mentions, or that
     the description lists as a follow-up, when others changed it last or it changed while it
     was read. It says so in fixed words that name nobody, and judges workability on the
     comments with the text of those that others edited removed.
   - `issue file`'s duplicate stop lists such an issue by its number and the reason only,
     never its title, and still stops.
   - `queue failed` does not count such an issue as a recorded failure.
   - For `task ready`, `claim` and `status`, such a queue-failure issue makes the sibling holds
     unknown, as in point 2: its title names the PR and its body the other failures, so which
     PR it holds is unknown, and leaving it out would lift its hold while a session may hold
     its claim.
2. **Fail closed, by what each read decides.** When the edits cannot be read, the CI review
   says the issue could not be confirmed, `issue file` lists the number and the reason only,
   and `queue failed` does not count the issue, so a failure is at worst filed twice, never
   not at all.
   For the sibling holds, what every queue-failure issue waits for is then unknown: `ready`
   leaves all of them out and fails, `claim` refuses them, and `status` says so.

## Enforcement

- `issue_line` (`xtask/src/review.rs`) with `Forge::issue_history`
  (`xtask/src/review/forge.rs`), which reads the edits after the comments; `duplicate_line`
  (`xtask/src/issue.rs`); `failures_of` (`xtask/src/queue.rs`); `queue_failures`
  (`xtask/src/task.rs`). Each uses `GitHub::edits` and `trust::edited`, and the review
  `trust::authored_texts`. The tests cover, between them, a renamed issue, an edited body, an
  edited decision record, a code owner's rename, a text that changed while it was read, and
  edits that cannot be read.
- The first bullet under "No mechanism" in ADR-20261203-2138 no longer holds. Its second
  bullet, that GitHub's one answer holds each text with its own last edit, holds for these
  reads too.
- **No mechanism:** `cargo xtask issue decide` still tells a queue failure by its title
  without the edit check (#438).

## Consequences

- `queue failed` and the review cost one more GraphQL request per trusted issue they weigh,
  and `ready`, `claim` and `status` one per trusted queue-failure issue; `claim` pays it only
  for a queue-failure issue.
- A queue-failure issue that others changed holds back every queue-failure issue, not only its
  PR's, until its author or a code owner edits it back: `ready` names it on stderr.
- In CI, the edits are read with the workflow's own token, which has `issues: read`. If GitHub
  refused it the editors, the review would confirm no issue and `queue failed` would file
  every failure anew; both fail closed, and the job's log names the error.

## Alternatives considered

- **Fail `queue failed` when the edits cannot be read.** A failure would then go unfiled,
  which is what the issue exists to prevent; a second issue costs less.
- **Treat a sibling that others changed, or whose edits cannot be read, as absent.** One
  session could then work a PR while another holds its sibling's claim (found in the local
  review of #437); leaving the issues out costs only a delay.
- **Make only that PR's holds unknown.** The PR comes from the title that someone else may have
  written, so which PR it is cannot be told.

## Evidence

- Issues #352 and #361, filed by `nami-agent[bot]` from the reviews of PR #353.
