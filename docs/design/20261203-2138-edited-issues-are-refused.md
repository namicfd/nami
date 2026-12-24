# ADR-20261203-2138: Issues and comments that others edited last are not believed

- Date: 2026-12-03
- Deciders: maintainer
- Summary: `issue show`, `task ready` and `task claim` refuse an issue whose title or body was
  last changed by anyone but its author or a code owner, and leave out a comment edited that
  way; when the edits cannot be read, they refuse the issue.
- Changed: 2026-12-23, #1122, ruled by the maintainer: the Context drops the freeze of ADRs, which
  ADR-20261222-1352 ended
- Changed: 2026-12-23, #1123, ruled by the maintainer: Amends is gone and point 1 stands on its own,
  since ADR-0021 now says it; Enforcement, the other reads check edits too (ADR-20261203-2250)
- Changed: 2026-12-23, #1168, ruled by the maintainer: point 1, the decision record is
  that of ADR-0021, point 7

## Context

ADR-0021, point 2, trusts an issue or comment by its author. Its bullet "Trust by author does not
cover later edits" says why that is not enough: any holder of `issues: write` (the agents' key, the
CI app's token, a workflow token with that permission) can edit the title and body of any issue and
any issue comment, and the author stays the same. Until this ADR nothing checked edits; issue #76
proposed refusing what anyone but the author or a code owner last edited.

PR #353 builds that check, and this ADR says what binds now.

## Decision

1. **An issue or comment that others edited last is not believed.** An issue whose title or body was
   last changed by anyone but its author or a code owner is not believed: `cargo xtask issue show`
   and `task claim` refuse it and say why, and `task ready` leaves it out and names it on stderr. A
   comment that anyone but its author or a code owner last edited is left out of `issue show` like
   an untrusted author's, and counted. For the decision record of ADR-0021, point 7, such a comment
   keeps its place but not its text, so it is no record, and an older record of the bot never
   answers in its place.
   An editor whom GitHub does not name (a deleted account), or whose two records of the last edit
   disagree, is nobody's and trusts nothing.
2. **Fail closed.** When the edits cannot be read, the issue is not read: `issue show` and
   `task claim` fail, and `task ready` leaves the issue out and exits non-zero, as for its
   other lookups. A comment whose edits were not read is left out.
3. **The edits are read after the text, and vouch only for the text that was read.** They
   come in one answer with the texts that they are the last edits of, and an edited title,
   body or comment whose text there is not the text that was read changed after it was read:
   nobody vouches for it, whoever edited it last, and it is refused or left out as above. So a
   trusted edit made after another's text was read cannot vouch for that text. A text that the
   answer shows unedited was unedited when it was read, which was earlier, so it needs no
   comparison; that is why the edits must be read last.

## Enforcement

- `GitHub::edits` (`xtask/src/issue/github.rs`) reads the edits through GraphQL: the body's
  `lastEditedAt`, `editor` and newest `userContentEdits` node, the last `RenamedTitleEvent`'s
  actor, and the same for the latest 100 comments, with the title, body and comment texts
  that they vouch for; `edits_from_json` marks an edited text that is not the text read as
  `Editor::Changed`. An answer in any other shape, or with an `errors` member, is an error.
- `trust::edited`, `trust::trusted_comments` and `trust::authored_texts`
  (`xtask/src/issue/trust.rs`), used by `issue show` (`xtask/src/issue.rs`) and by `task ready`
  and `claim` (`xtask/src/task.rs`). Tests cover an unedited issue, one edited by its author,
  by a code owner, by `nami-ci[bot]`, by an outsider and by the bot on a code owner's issue, an
  unnamed editor, a renamed title, edited comments, an edited record, a failed lookup, and a
  title, body or comment that changed after it was read.
- ADR-20261203-2250 makes the same check in four other reads of an issue's text, and in `issue
  decide`.
- **No mechanism:** that GitHub's one answer holds each text with its own last edit. Nothing here
  can check that, and the decision rests on it.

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
- That REST and GraphQL send an edited text byte for byte alike was not checked live, since
  agents read issue text only through `issue show`. If they differ, an edited issue or comment
  reads as changed and is refused or left out until a code owner looks: it fails closed, and
  an unedited one is never compared.

## Alternatives considered

- **Refuse an issue that anyone else ever edited.** Its author could then never restore it;
  only a new issue would do.
- **Read the edits through REST.** REST names no editor.
- **Read the edits after the text, without comparing the texts.** A trusted edit after the
  text was read then vouched for another's text read before it (found in the CI review of PR
  #353).
- **Read the edits before and after the text, and refuse when they differ.** That costs one
  more request per issue, and `task ready` prints titles from one listing of every issue, so
  it would need a third read per issue.
- **Drop an edited comment from the decision rules.** An older record of the bot would then
  answer in its place (found in the local review of #353).

## Evidence

- Issue #76, filed by `nami-agent[bot]`.
- A live GraphQL read of issue #200 on 2026-12-03, which the bot edited twice: `editor` and
  `userContentEdits` name the bot as `nami-agent` with `__typename` `Bot`, and the newest edit
  comes first. The REST API writes the same login as `nami-agent[bot]`.
- On 2026-12-03, none of the 64 open issues had an edited body, a renamed title or an edited
  comment, so the change refused none of them.
