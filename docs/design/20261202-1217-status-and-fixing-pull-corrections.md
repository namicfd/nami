# ADR-20261202-1217: Three ADRs say what the status rules and `task ready` now do

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-20261129-1613 (Enforcement, Known gaps, and the last alternative: what
  `adr-in-force` and `adr-status` read and reject), ADR-20261202-0629 (Context, Enforcement
  of point 5, and Consequences: whether `task ready` lists an issue that a request includes),
  ADR-0021 (point 3, the table's Listed row, and Enforcement: when `ready` lists an issue)
- Summary: `adr-in-force` and `adr-status` read a status line in any form, and `adr-status`
  rejects every status line that does not begin `- Status: Superseded by ADR-` as the file is
  saved, so both known gaps of ADR-20261129-1613 are closed. `cargo xtask task ready` leaves
  out, and `claim` refuses, an issue while an open pull request by the bot or a code owner
  closes it.

## Context

Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR. Four merged pull
requests changed the code and left the text of three ADRs behind, as ADR-20261201-1512 found for
four others:

- **#201** (fixes #132) made `adr-in-force` and `adr-status` read a status line in any form,
  through `adr::index::status_value`.
- **#228** dropped `- Status: Accepted` from the fixtures of `adr-number` and `adr-section`, so
  that the ratchet let `adr-status` reject it.
- **#229** (fixes #200) made `adr-status`, the per-file rule that the edit hook runs, reject
  `Proposed`, `Accepted` and `Deprecated`.
- **#230** (fixes #220) made `cargo xtask task ready` and `claim` hold an issue while an open
  pull request by `nami-agent[bot]` or a code owner closes it, through `fixing_pull_hold` in
  `xtask/src/task.rs`.

Issue #236 asks for the corrections that #201, #228 and #229 make necessary. The maintainer's
supervisor session added those of #230 to this ADR, so that they cost one approval; they have no
issue of their own.

## Decision

This ADR decides nothing new. Each point says which text is now wrong and what holds instead.

1. **ADR-20261129-1613, Enforcement, `adr-in-force`.** Read "it reads every line of an ADR
   that starts with `- Status:`, in any case" as "it reads every status line that
   `adr::index::status_value` finds: a list item with the bullet `-`, `*` or `+`, at any
   indentation, nested up to four bullets deep (`MAX_BULLETS`), whose key is `status` in any
   case, with or without emphasis and spacing around it, followed by a colon". What it reports
   also includes a successor in another form than `- Status: Superseded by ADR-<id>`. The
   forms that neither rule reads are listed in the rule's detail (`cargo xtask rules`).
2. **ADR-20261129-1613, Enforcement, `adr-status`.** "Well formed" means that the line begins,
   with no indentation, with `- Status: Superseded by ADR-`. Any other status (`Proposed`,
   `Accepted`, `Deprecated`), and a status line in any other form, is malformed, so the edit
   hook reports it as the file is saved. Whether the line names an ADR is still
   `adr-in-force`'s check.
3. **ADR-20261129-1613, Known gaps, the first two items.** Both gaps are closed. The edit hook
   flags `- Status: Accepted` (point 2), and no fixture on `main` carries it: #228 dropped it
   from the fixtures of `adr-number` and `adr-section`, and `adr-index` has had no fixtures
   since #180. The other forms of a status line are read by both rules (point 1). The third
   gap, prose, stands.
4. **ADR-20261129-1613, Alternatives considered, the last item.** "Make `adr-status` reject
   every status but `Superseded by`" is what #229 did; read it as taken, not rejected.
5. **ADR-0021, point 3, the table's row "Listed by `cargo xtask task ready` when", Issue
   column, and the Enforcement item for `ready` and `claim`.** Add: "and no open pull request
   by the bot or a code owner closes it". `claim` refuses such an issue with the same reason.
   A description closes an issue as `crate::pr::closes` reads it; a pull request by anyone
   else is never read. This hold is the one that ADR-20261202-0629's Enforcement of point 5
   already expected ("until #220 makes `ready` hold it"), and #230 built it. ADR-0021's
   Enforcement item for queue-failure issues stays true as written.
6. **ADR-20261202-0629, Context, Enforcement of point 5, and Consequences.** While the
   request's pull request is open, `ready` no longer lists an issue that the request includes,
   and `claim` refuses it: that pull request is the bot's and says `Fixes #<n>`, so
   `fixing_pull_hold` holds the issue. Read "which `ready` still lists" (Context) and
   "`cargo xtask task ready` keeps offering it while the PR is open" (Consequences) as "which
   `ready` lists until the request's pull request is open". Read "`ready` holds an issue that
   an open PR closes only for queue-failure issues" (Consequences) as "`ready` and `claim`
   hold every issue that an open pull request by the bot or a code owner closes". Before the
   request's pull request is opened, nothing holds the issue, so the supervisor's practice
   that Enforcement and Consequences describe, briefing no other agent on such an issue,
   still holds; "until #220 makes `ready` hold it" (Enforcement) and "Until it does so for
   every issue (#220)" (Consequences) end it only from the moment the pull request is open.

## Enforcement

No new mechanism. Each point is enforced where the code already does it:

- Points 1 to 4: `adr::index::status_value` in `xtask/src/adr/index.rs`, tested by
  `status_values_are_read_in_any_form`; `adr-in-force` in `xtask/src/adr/rules.rs`, tested by
  `status_lines_in_other_forms_are_reported` and `adrs_on_main_are_in_force`; `check_adr` and
  `ADR_STATUSES` in `xtask/src/tidy/docs.rs` (`adr-status`), tested by `adr_rules_fire`; and
  the fixtures `adr-status.passes.fixture` and `adr-status.fires.fixture`.
- Points 5 and 6: `fixing_pull_hold` in `xtask/src/task.rs`, which `ready_issues` and the
  issue path of `claim` call, tested by `an_issue_that_an_open_pull_request_fixes_is_held` in
  `xtask/tests/task_commands.rs`.

## Consequences

- The three ADRs, read with this one, say what the code does. `AGENTS.md` (Workflow) says the
  same in the same pull request: `task ready` may offer an issue that a request includes until
  the request's pull request is open.
- `.claude/skills/chief-of-staff/delegation.md` says that such an issue "stays listed by `task
  ready`: brief no other agent on it". The instruction stays needed for the time before the
  pull request is opened (point 6).

## Alternatives considered

- **Edit the three ADRs in place.** ADR-20261129-1613, point 3, forbids it: these are not a
  status line, links or a mechanical change applied to every ADR.
- **One ADR for #236 and another for #230.** Two code-owner approvals for a few sentences.

## Evidence

- Issue #236, filed by `nami-agent[bot]` from PR #229.
- PR #201 (63f196c): `status_value` and `MAX_BULLETS`.
- PR #228 (e334548): the `adr-number` and `adr-section` fixtures without `- Status: Accepted`.
- PR #229 (166ccdf): `ADR_STATUSES` holds only `- Status: Superseded by ADR-`.
- PR #230 (80f9dc5): `fixing_pull_hold`, called from `ready_issues` and `claim`.
- PR #180 (e7dd2a6): deleted the `adr-index` fixtures with the committed index.
