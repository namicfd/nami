# ADR-20261129-1613: An ADR on `main` is in force; its pull request is the proposal

- Date: 2026-11-29
- Deciders: maintainer
- Amends: ADR-0000 (points 3, 4 and 5, and its enforcement), ADR-0015 (point 4: an ADR "with
  status `Proposed`"), ADR-0020 ("When an ADR is needed" and the pull-request tables: the
  `Proposed` ADR), ADR-20261128-1856 (point 6: the index columns), ADR-20261129-0742 (point 2:
  how each kind is accepted)
- Summary: An ADR on `main` is in force: its pull request was the proposal, and the merge was the
  decision. A rejected ADR's pull request is closed. No ADR has a `Proposed` or `Accepted` status;
  the only status is `Superseded by ADR-<id>`. An ADR on `main` is edited in place when what it
  says no longer holds or its decision changes (ADR-20261222-1352).
- Changed: 2026-12-22, #1103, ruled by the maintainer: the Summary and points 1, 3, 4, 5 and 7
  follow ADR-20261222-1352 and name the ADR that changed ADR-0008; Enforcement and the known gaps
  say which status lines the two rules read

## Context

ADR-0000 gave every ADR a status: `Proposed` when an agent wrote it, `Accepted` once a human
accepted it. In practice the pull request did that job twice. Policy ADRs merged with status
`Proposed` after the code owner approved their pull request, and then waited for a second edit
that set `Accepted`, which mostly never came: on 2026-11-29, 20 of the 38 ADRs on `main` said
`Proposed`, and a 21st, ADR-0021, said that only its point 6 was accepted. Agents and reviewers could
not tell which rules bound them, and some ADRs wrote their effect as conditional ("Amends,
once accepted: ADR-0001").

The maintainer decided on 2026-11-29: "the proposed / decided is a bit pointless anyway. The PR
is the proposal, and approving, merging or rejecting it is deciding the ADR."

## Decision

1. **An ADR on `main` is in force.** Its pull request is the proposal, and merging it is the
   decision. Rejecting it means closing the pull request. For a policy ADR, the code owner's
   approval of the merge is the maintainer's decision (ADR-0008, CODEOWNERS on `docs/design/`); a
   technical ADR is decided by the approval that merges it (ADR-20261129-0742, which amends
   ADR-0008's "Decisions" line for it). This replaces ADR-0000 point 5's "Only a human may accept
   one" and ADR-20261129-0742 point 2's acceptance by status.
2. **No ADR has a `Proposed`, `Accepted` or `Deprecated` status.** An ADR has no status line,
   with one exception: when a new ADR supersedes it, the pull request that merges the new ADR
   adds `- Status: Superseded by ADR-<id>` to the old one. A decision that is withdrawn with
   nothing in its place is superseded by an ADR that says so. This replaces ADR-0000 point 3.
3. **An ADR on `main` is edited in place** when what it says no longer holds or its decision
   changes, with a `- Changed:` line in its header. ADR-20261222-1352 says how, and which edits
   need no line.
4. **Every ADR on `main` when this ADR merges is in force from that merge, in full.** Text in it
   that waits for acceptance ("once accepted", "the rest of this ADR is still Proposed", "this ADR
   is accepted before then") reads as met. That includes each ADR listed under Evidence as
   `Proposed`, ADR-0021's points 1 to 5 and 7, and the amendments that ADRs 0034, 0039, 0040,
   0041, 0042 and 0043 make "once accepted". This holds until an edit in place says it in the ADR
   itself (point 3).
5. **This pull request deletes every ADR's status line.** It is a mechanical change applied to
   every ADR and recorded here, like ADR-0015's rename. The lines it deletes are listed under
   Evidence.
6. **The index shows no status.** The Status column of ADR-20261128-1856 point 6 becomes a
   Superseded by column, which shows what the `Superseded by` line names. In the Amended by
   column, an amending ADR is marked only when it is superseded.
7. **A change that reverses or narrows an earlier decision needs a policy ADR, not a `Proposed`
   one** (ADR-0020, "When an ADR is needed"): an edit in place of the ADR that holds the decision,
   or a new ADR if none does (ADR-20261222-1352, point 6). A check for a rule that an ADR or
   `TIGER_STYLE.md` already states needs no ADR. An agent whose change needs a new ADR writes it
   with `cargo xtask adr new --policy <slug>`. Its pull request is the proposal; the maintainer
   decides by approving it, or rejects it by closing it. This replaces the ADR "with status
   `Proposed`" of ADR-0015 point 4 and of ADR-0020 ("When an ADR is needed", and the `Proposed`
   ADR in the tables of its points 3 and 5): read each as the policy ADR that the pull request
   adds or edits.

## Enforcement

- **Tidy, `adr-in-force`** (workspace rule, so `just check` and CI): it reads every status line
  that `adr::index::status_value` finds, wherever it stands: a list item with the bullet `-`, `*`
  or `+`, at any indentation, nested up to four bullets deep (`MAX_BULLETS`), whose key is
  `status` in any case, with or without emphasis and spacing around it, followed by a colon. It
  reports any status but `Superseded by ADR-<id>`, a second status line, one below the header, and
  a successor without an ID or in another form than `- Status: Superseded by ADR-<id>`, so that
  the one status line it allows is the one that `adr-kind` and the index read. The forms that
  neither this rule nor `adr-status` reads are listed in the rule's detail (`cargo xtask rules`).
- **Tidy, `adr-status`** (source rule, so the edit hook too): a status line, if there is one,
  begins with `- Status: Superseded by ADR-`, with no indentation. Any other status (`Proposed`,
  `Accepted`, `Deprecated`), and a status line in any other form, is reported as the file is
  saved. Whether the line names an ADR is `adr-in-force`'s check. An ADR no longer needs one.
- **`cargo xtask adr new`** writes no status line.
- **`cargo xtask adr index --write`** writes the Superseded by column (point 6), and
  `adr-index-doc` keeps the indexes current.
- **`adr-kind`** still reads a policy ADR's `Superseded by` line, so a technical ADR cannot
  supersede a policy ADR.
- **CODEOWNERS** on `docs/design/` makes the code owner's approval the decision on a policy ADR
  (point 1).

## Consequences

- What `main` says is what binds. An agent or reviewer reads an ADR and follows it, with no
  status to weigh.
- Approving a pull request that adds or amends an ADR is the decision itself. The maintainer
  can no longer merge an ADR to discuss it later; an ADR that is not decided stays in an open
  pull request.
- AGENTS.md, the pull request template, the reviewer prompts and the guardrail playbook ask for
  a policy ADR where they asked for a `Proposed` one. AGENTS.md's one-line rules name the
  amendments that point 4 puts in force where they change a rule it states: ADR-0043's row
  stencils and named state structs, ADR-0039's exact accumulator, and ADR-0040's `libibverbs`
  and `fabric` crate.
- ADR-20261129-0742 point 7 lets ADRs 0034 to 0043 move to `docs/decisions/` once their policy
  part is accepted or split out. Their policy parts are now in force; a move still deletes a
  code-owned file and waits for the code owner.

### Known gaps

- **Prose is not parsed.** The bodies of existing ADRs still say "Proposed" or "once accepted" in
  places, and `docs/ARCHITECTURE.md`'s table keeps its own states. Point 4 says how to read them.

## Alternatives considered

- **Keep the statuses, and have the maintainer set `Accepted`.** Rejected by the maintainer:
  the pull request already is the proposal and its approval the decision, and the second step
  mostly never happened.
- **A `- Supersedes:` line on the new ADR,** computed into the old one's row like `Amends`, so
  that no ADR on `main` is ever edited. Not taken now: `adr-kind` and the index already read
  the `Superseded by` line, no ADR is superseded yet, and ADR-0000 has always allowed that
  edit. It can replace the line later in a small change.
- **A `- Decided by:` line on policy ADRs.** Rejected: the code owner's approval of the merge
  records it, and `- Deciders:` already names them.

## Evidence

- The maintainer's decision, 2026-11-29, quoted under Context.
- The status lines this pull request deletes (point 5), as they stood on `main` at 2a69d9d
  (no ADR changed since 83179fe, where this pull request started):
  - `Accepted`: ADR-0001, 0002, 0005, 0007, 0008, 0009, 0010, 0011, 0012, 0013, 0014, 0015;
  - `Accepted (amendment proposed in ADR-20261128-1856)`: ADR-0000;
  - `Accepted (amended by ADR-0013)`: ADR-0003, 0006;
  - `Accepted (amended by ADR-0014)`: ADR-0004;
  - `Accepted (2026-11-28, by the maintainer)`: 0017, which ADR-20261129-1827 replaced and #1103
    deleted;
  - `Proposed (point 6 Accepted, 2026-11-26, by the maintainer)`: ADR-0021;
  - `Proposed`: ADR-0018, 0019, 0020, 0022, 0023, 0032 to 0043, ADR-20261128-1856,
    ADR-20261129-0635 and ADR-20261129-0742.
