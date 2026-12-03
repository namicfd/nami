# ADR-20261203-2138: Issues and comments that others edited last are not believed

- Date: 2026-12-03
- Deciders: maintainer
- Amends: ADR-0021 (point 2, the bullet "Trust by author does not cover later edits"; and the
  Enforcement lines for `cargo xtask issue show`, `task ready` and `claim`)
- Summary: `issue show`, `task ready` and `task claim` refuse an issue whose title or body was
  last changed by anyone but its author or a code owner, and leave out a comment edited that
  way; when the edits cannot be read, they refuse the issue.

## Context

ADR-0021, point 2, trusts an issue or comment by its author. Its bullet "Trust by author does
not cover later edits" says why that is not enough: any holder of `issues: write` (the agents'
key, the CI app's token, a workflow token with that permission) can edit the title and body of
any issue and any issue comment, and the author stays the same. It ends: "Nothing checks edits
yet; issue #76 proposes refusing what anyone but the author or a code owner last edited."

PR #353 builds that check. Since ADR-20261129-1613, an ADR on `main` changes only through a new
ADR, so this one says what binds now.

## Decision

1. **Read the bullet's last two sentences as follows.** An issue whose title or body was last
   changed by anyone but its author or a code owner is not believed: `cargo xtask issue show`
   and `task claim` refuse it and say why, and `task ready` leaves it out and names it on
   stderr. A comment that anyone but its author or a code owner last edited is left out of
   `issue show` like an untrusted author's, and counted. For point 7's decision record, such a
   comment keeps its place but not its text, so it is no record, and an older record of the
   bot never answers in its place. An editor whom GitHub does not name (a deleted account), or
   whose two records of the last edit disagree, is nobody's and trusts nothing.
2. **Fail closed.** When the edits cannot be read, the issue is not read: `issue show` and
   `task claim` fail, and `task ready` leaves the issue out and exits non-zero, as for its
   other lookups. A comment whose edits were not read is left out.
3. **The edits are read after the text they vouch for,** so one edit between the two reads is
   seen.

## Enforcement

- `GitHub::edits` (`xtask/src/issue/github.rs`) reads the edits through GraphQL: the body's
  `lastEditedAt`, `editor` and newest `userContentEdits` node, the last `RenamedTitleEvent`'s
  actor, and the same for the latest 100 comments. An answer in any other shape, or with an
  `errors` member, is an error.
- `trust::edited`, `trust::trusted_comments` and `trust::authored_texts`
  (`xtask/src/issue/trust.rs`), used by `issue show` (`xtask/src/issue.rs`) and by `task ready`
  and `claim` (`xtask/src/task.rs`). Tests cover an unedited issue, one edited by its author,
  by a code owner, by `nami-ci[bot]`, by an outsider and by the bot on a code owner's issue, an
  unnamed editor, a renamed title, edited comments, an edited record, and a failed lookup.
- **No mechanism:**
  - the CI review's descriptions of follow-up issues and the duplicate list of `issue file`,
    which print a title (#352), and the CI review's decision history and the queue-failure
    titles that `queue failed` and the sibling holds read (#361);
  - another's edit followed by an edit by the author, both between the two reads: the text
    that was read is believed though it is the other's.

## Consequences

- A vandalised issue leaves the agents' reach until its author or a code owner edits it back.
  `task ready` names it, so somebody sees it.
- Only the latest 100 comments' edits are read. An older comment is left out of `issue show`,
  and a decision record older than the latest 100 comments cannot answer, so such an issue
  waits for a code owner. No issue has come near that many comments.
- `ready` and `claim` cost one more request per issue that passes the cheap checks.
- The order of `userContentEdits`, newest first, rests on a live read (Evidence). If it were
  the other way round, an edit by the author would read as unknown, and the issue would be
  refused: it fails closed.

## Alternatives considered

- **Refuse an issue that anyone else ever edited.** Its author could then never restore it;
  only a new issue would do.
- **Read the edits through REST.** REST names no editor.
- **Drop an edited comment from the decision rules.** An older record of the bot would then
  answer in its place (found in the local review of #353).

## Evidence

- Issue #76, filed by `nami-agent[bot]`.
- A live GraphQL read of issue #200 on 2026-12-03, which the bot edited twice: `editor` and
  `userContentEdits` name the bot as `nami-agent` with `__typename` `Bot`, and the newest edit
  comes first. The REST API writes the same login as `nami-agent[bot]`.
- On 2026-12-03, none of the 64 open issues had an edited body, a renamed title or an edited
  comment, so the change refused none of them.
