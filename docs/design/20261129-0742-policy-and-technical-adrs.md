# ADR-20261129-0742: Policy ADRs and technical ADRs

- Status: Proposed
- Date: 2026-11-29
- Deciders: maintainer
- Amends: ADR-0000 (points 1, 5 and 6: where an ADR lives, who accepts it, the index),
  ADR-0008 (its "Decisions" line), ADR-20261128-1856 (points 1, 2, 5 and 6: the directory,
  `adr new`, references and the index)
- Summary: Policy ADRs, anything that could loosen a safeguard, stay in the code-owned
  `docs/design/`. Technical ADRs, decided within the rules, go in the unowned `docs/decisions/`
  and merge like any change. One ID space; `adr new` takes `--policy` or `--technical`. A
  technical ADR never amends or supersedes a policy ADR.

## Context

Every file in `docs/design/` is owned by the code owner (ADR-0008), so every ADR waits for the
maintainer. Most of them do not need to. The architecture ADRs of #45 decide numerical
methods, mesh blocks and how a run is composed: decisions made inside the existing rules, which
cannot loosen a safeguard. They waited for the maintainer like a change to the review model.

The maintainer wants to approve only the decisions that could loosen a safeguard. Ordinary
pull requests are approved by the `nami-reviewer` app once CI's AI review is clean (#98). An
ADR that only decides how the code is built can merge the same way, if a check keeps a
decision that changes policy out of the unowned directory.

## Decision

1. **Two kinds of ADR, in two directories.**
   - **Policy ADRs** stay in `docs/design/`, owned by the code owner. They decide review,
     merging, CI, protected paths, the rules and checks themselves (lints, tidy, dependencies,
     `unsafe`, determinism, references and their thresholds), the agents' workflow, or
     anything else that could loosen a safeguard.
   - **Technical ADRs** go in `docs/decisions/`, which has no code owner. They decide
     numerics, data layout, architecture and interfaces, within the existing rules. They
     merge like any pull request: the reviewer app approves the head once the AI review is
     clean.
   - **When in doubt, it is policy.** A decision with a technical part and a policy part is
     split: the policy part is a policy ADR, and the technical ADR cites it in parentheses as
     context.
2. **Only a human accepts a policy ADR** (ADR-0000, point 5, now for policy ADRs only). A
   technical ADR is accepted the way any change is: its pull request may set `Accepted`, and
   the approval that merges it accepts it. ADR-0000's other points hold for both kinds:
   sections, statuses, and no edits after acceptance but the status line, links and recorded
   mechanical changes.
3. **A technical ADR never amends or supersedes a policy ADR.** If it has to, it is a policy
   ADR. A policy ADR may amend or supersede either kind.
4. **One ID scheme for both kinds** (ADR-20261128-1856). `cargo xtask adr new --policy <slug>`
   writes `docs/design/YYYYMMDD-HHMM-<slug>.md`, and `--technical` writes it in
   `docs/decisions/`. The kind is required and has no default, so that every new ADR is
   classified on purpose. The free minute is free across both directories.
5. **Every ID check covers both directories:** the file names (`adr-id`), clashes (`adr-number`
   and the `adr clashes` job), references (`adr-reference`: `ADR-` and a digit names an ADR in
   either directory), the summary line (`adr-summary`) and the index entry (`adr-index`).
6. **Each directory has its own generated index,** `docs/design/README.md` and
   `docs/decisions/README.md`, both written by `cargo xtask adr index --write` and checked by
   `adr-index-doc`. The Amended by column names the amending ADRs of either kind, with a link
   into the other directory where needed.
7. **ADRs 0035 to 0038 move to `docs/decisions/` and keep their IDs:** scope and roadmap,
   numerical methods, extension points and composition, and mesh, blocks and the time loop.
   Each decides how nami is built within the rules and amends no policy ADR. The move renames
   their files and changes the links to them, in `docs/ARCHITECTURE.md`; no text of theirs
   changes, so ADR-0000 point 4 holds, as for ADR-0015's rename.
8. **The other ADRs stay in `docs/design/`.** ADRs 0000 to 0033 are policy. ADRs 0034 and 0039
   to 0043, the rest of #45's, each amend a policy ADR once accepted, and point 3 forbids that
   to a technical ADR:
   - ADR-0034 amends ADR-0001 (Athena++ and AthenaK among the pinned tools);
   - ADR-0039 amends ADR-0005 (how conservation totals are summed across blocks);
   - ADR-0040 amends ADR-0001 and ADR-0014 (a system library and a second crate with
     `unsafe`);
   - ADR-0041 amends ADR-0001 (a Python output reader in `tools/`);
   - ADR-0042 amends ADR-0007 and ADR-0001 (thresholds as Rust constants, a second source of
     reference data);
   - ADR-0043 amends ADR-0003 (row stencils, named state structs, and `f64::sqrt`, which the
     rules ban today).

   They can move once their policy parts are accepted on their own, or split out into policy
   ADRs.

## Enforcement

- **CODEOWNERS** owns `docs/design/` and has no line for `docs/decisions/`. Moving an ADR out
  of `docs/design/` deletes a code-owned file, so reclassifying a policy ADR as technical still
  waits for the code owner.
- **Tidy, `adr-kind`** (workspace rule): a technical ADR whose `- Amends` line names a policy
  ADR outside parentheses, or that a policy ADR's status line names as its successor
  (`Superseded by`), is reported, and the message says to file it as policy or split it.
- **Tidy's other ADR rules** read both directories: `adr-id`, `adr-number`, `adr-index`,
  `adr-index-doc`, `adr-reference` and `adr-summary`. The `adr clashes` job reads both
  directories on `main` and in every pull request.
- **`cargo xtask adr new`** refuses to write an ADR without `--policy` or `--technical`, and
  its message says what each kind covers.
- **The AI review checks the classification.** The lead prompt of CI's review
  (`.claude/skills/review-pr/ci.md`) and the local `review-pr` skill make a new or moved ADR
  in `docs/decisions/` that decides policy a blocking finding.

## Consequences

- A technical ADR, such as the next one on time stepping or output, merges without the
  maintainer, once CI and the AI review pass. The maintainer approves only policy ADRs.
- An agent picks the kind when it starts an ADR, and has to know which decisions are policy.
  Point 1's list and the `adr new` message say it.
- A decision that touches both kinds costs two ADRs instead of one.
- `docs/design/README.md` lists only policy ADRs; the technical ones are in
  `docs/decisions/README.md`. The process text is the same in both.

### Known gaps

- **Classification is judgment.** A policy decision written as a technical ADR, with no
  `- Amends` line, passes tidy. The AI review is the check, with the maintainer's sampled
  audits (ADR-0008) behind it.
- **Prose is not parsed.** A technical ADR that changes a policy ADR without saying so in its
  `- Amends` line, or a supersession written anywhere but the policy ADR's status line, is
  not seen by `adr-kind`.
- **A pull request that adds a technical ADR and also touches a protected path** still waits
  for the code owner, as any such pull request does.

## Alternatives considered

- **Keep every ADR code-owned.** Rejected: it is the cost this ADR removes. Most ADRs to come
  are technical.
- **One directory, with a `- Kind:` header line and CODEOWNERS on the policy files by name.**
  Rejected: CODEOWNERS cannot match a header line, so every new policy ADR would need its own
  CODEOWNERS line, and a missing line would leave it unowned. A directory is owned by one line,
  and a new file in it is owned at once.
- **Move all of 0034 to 0043.** Rejected for 0034 and 0039 to 0043: each amends a policy ADR,
  which a technical ADR must not do (point 3). Editing their amendments out would change
  decisions that the maintainer has not accepted yet.
- **One index for both kinds.** Rejected as no simpler: the per-file index check would need
  paths instead of names, and the maintainer reads the policy list on its own.
- **A default kind for `adr new`.** Rejected: an agent that forgets the flag would file a
  policy ADR as technical, or the other way round, without a decision.

## Evidence

- `.github/CODEOWNERS` on `main` before this ADR: `/docs/design/ @cxkoda`, so every ADR waited
  for the code owner.
- #45 added ADRs 0034 to 0043. Of them, 0035 to 0038 have no `- Amends` line; the other six
  amend ADR-0001, 0003, 0005, 0007 or 0014.
- #98: the reviewer app approves a pull request's head once CI's AI review is clean.
