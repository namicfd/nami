# ADR-20261129-0742: Policy ADRs and technical ADRs

- Date: 2026-11-29
- Deciders: maintainer
- Amends: ADR-0008 (its "Decisions" line)
- Summary: Policy ADRs, anything that could loosen a safeguard, stay in the code-owned
  `docs/design/`. Technical ADRs, decided within the rules, go in the unowned `docs/decisions/`
  and merge like any change. One ID space; `adr new` takes `--policy` or `--technical`. A
  technical ADR never amends or supersedes a policy ADR.
- Changed: 2026-12-23, #1122, ruled by the maintainer: point 2, how each kind is decided
  (ADR-20261129-1613) and edited in place (ADR-20261222-1352); points 5 and 6 and the
  Consequence on the README files, no index is committed (ADR-20261201-1517); point 7, technical
  ADRs exist; Enforcement and the second known gap follow; Amends no longer names ADR-0000 and
  ADR-20261128-1856, which say so themselves
- Changed: 2026-12-25, #1310, ruled by the maintainer: point 2, the code owner's
  approver may give the approval (ADR-0033, point 7)

## Context

Every file in `docs/design/` is owned by the code owner (ADR-0008), so every ADR waits for the
maintainer. Most of the ADRs to come do not need to. The architecture ADRs of #45 are mostly
about numerical methods, mesh blocks and how a run is composed, decisions made inside the
existing rules, yet they wait for the maintainer like a change to the review model.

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
2. **Only the code owner decides a policy ADR** (ADR-0000, point 5): their approval of the
   merge is the decision (ADR-20261129-1613, point 1). Their approver may give it, but passes a
   policy choice that no ruling covers to the maintainer (ADR-0033, point 7). A technical ADR is
   decided the way any change is, by the approval that merges it. ADR-0000's other points hold for both kinds: the
   sections, no status but `Superseded by`, and edits in place with a `- Changed:` line
   (ADR-20261222-1352).
3. **A technical ADR never amends or supersedes a policy ADR.** If it has to, it is a policy
   ADR. A policy ADR may amend or supersede either kind.
4. **One ID scheme for both kinds** (ADR-20261128-1856). `cargo xtask adr new --policy <slug>`
   writes `docs/design/YYYYMMDD-HHMM-<slug>.md`, and `--technical` writes it in
   `docs/decisions/`. The kind is required and has no default, so that every new ADR is
   classified on purpose. The free minute is free across both directories.
5. **Every ID check covers both directories:** the file names (`adr-id`), clashes (`adr-number`
   and the `adr clashes` job), references (`adr-reference`: `ADR-` and a digit names an ADR in
   either directory) and the summary line (`adr-summary`).
6. **Each kind has its own generated index.** `cargo xtask adr index` prints both, and neither is
   committed (ADR-20261201-1517). The Amended by column names the amending ADRs of either kind,
   with a link into the other directory where needed.
7. **No existing ADR moves now.** ADRs 0000 to 0033 are policy. The architecture ADRs of #45,
   0034 to 0043, are mostly technical, but each also holds policy. Point 1 has a mixed decision
   split; until it is, "when in doubt, it is policy" keeps it in `docs/design/`:
   - 0034, 0039, 0040, 0041, 0042 and 0043 amend a policy ADR (ADR-0001, 0003,
     0005, 0007 or 0014: pinned tools, conservation sums, a system library and `unsafe`, a
     Python reader, thresholds and reference data, row stencils and named state structs), which
     point 3 forbids to a technical ADR;
   - 0036 and 0037 require every selectable combination to pass its reference tiers, a
     verification rule that no policy ADR outside #45 holds (ADR-0007 does not);
   - 0038 enforces that `kernels` depends only on `base` and `libm`, and at review makes a
     design that changes the block size per block, or allocates in the time loop, need a new
     ADR;
   - 0035 and 0037 make a new extension point need an ADR, a workflow rule, and 0035 has the
     maintainer accept M3's ADR.

   Each can move to `docs/decisions/` once its policy part is accepted on its own or split out
   into a policy ADR, in a pull request that the code owner approves (Enforcement, first
   bullet).

## Enforcement

- **CODEOWNERS** owns `docs/design/` and has no line for `docs/decisions/`. Moving an ADR out
  of `docs/design/` deletes a code-owned file, so reclassifying a policy ADR as technical still
  waits for the code owner.
- **Tidy, `adr-kind`** (workspace rule): a technical ADR whose `- Amends` line names a policy
  ADR outside parentheses, or that a policy ADR's status line names as its successor
  (`Superseded by`), is reported, and the message says to file it as policy or split it.
- **Tidy's other ADR rules** read both directories: `adr-id`, `adr-number`, `adr-index-doc`,
  `adr-reference` and `adr-summary` among them. The `adr clashes` job reads both
  directories on `main` and in every pull request.
- **`cargo xtask adr new`** refuses to write an ADR without `--policy` or `--technical`, and
  its message says what each kind covers.
- **The AI review checks the classification and the edits.** The lead prompt of CI's review
  (`.claude/skills/review-pr/ci.md`) and the local `review-pr` skill read every ADR in
  `docs/decisions/` that a pull request adds, moves there or changes. One that decides policy,
  or that the change gives policy, is a blocking finding, and so is an edit in place without a
  true `- Changed:` line (ADR-20261222-1352, Enforcement). An edit of a policy ADR also waits for
  the code owner; for a technical ADR, this review is the only mechanism.

## Consequences

- A technical ADR, such as the next one on time stepping or output, merges without the
  maintainer, once CI and the AI review pass. The maintainer approves only policy ADRs.
- An agent picks the kind when it starts an ADR, and has to know which decisions are policy.
  Point 1's list and the `adr new` message say it.
- A decision that touches both kinds costs two ADRs instead of one.
- `cargo xtask adr index` lists each kind in a table of its own. The process is in
  `docs/design/README.md`, to which `docs/decisions/README.md` points.

### Known gaps

- **Classification is judgment.** A policy decision written as a technical ADR, with no
  `- Amends` line, passes tidy. The AI review is the check, with the maintainer's sampled
  audits (ADR-0008) behind it.
- **No check but the review judges an edit of a technical ADR.** No tidy rule compares an ADR
  with its text on `main`, so a rewrite without its `- Changed:` line that the AI review misses
  merges on the reviewer app's approval. For a policy ADR, CODEOWNERS still holds.
- **Prose is not parsed.** A technical ADR that changes a policy ADR without saying so in its
  `- Amends` line, or a supersession written anywhere but the policy ADR's status line, is
  not seen by `adr-kind`.
- **Parentheses are context.** `adr-kind` reads the `- Amends` line as the index does, so a
  policy ADR named inside a parenthesis there, such as `- Amends: ADR-0036 (and ADR-0005 point
  4)`, passes. The AI review reads the line too.
- **A pull request that adds a technical ADR and also touches a protected path** still waits
  for the code owner, as any such pull request does.

## Alternatives considered

- **Keep every ADR code-owned.** Rejected: it is the cost this ADR removes. Most ADRs to come
  are technical.
- **One directory, with a `- Kind:` header line and CODEOWNERS on the policy files by name.**
  Rejected: CODEOWNERS cannot match a header line, so every new policy ADR would need its own
  CODEOWNERS line, and a missing line would leave it unowned. A directory is owned by one line,
  and a new file in it is owned at once.
- **Move the architecture ADRs 0034 to 0043 now.** Rejected: each holds policy (point 7).
  Splitting it out would edit decisions that the maintainer has not accepted yet, so it waits
  for their review of those ADRs. A first version of this pull request moved 0035 to 0038, and
  its AI review found the policy in them.
- **One index for both kinds.** Rejected as no simpler: the per-file index check would need
  paths instead of names, and the maintainer reads the policy list on its own.
- **A default kind for `adr new`.** Rejected: an agent that forgets the flag would file a
  policy ADR as technical, or the other way round, without a decision.

## Evidence

- `.github/CODEOWNERS` on `main` before this ADR: `/docs/design/ @cxkoda`, so every ADR waited
  for the code owner.
- #45 added ADRs 0034 to 0043. Six of them amend ADR-0001, 0003, 0005, 0007 or 0014. Of the
  other four, 0036 point 3 and 0037 point 5 hold the combination rule, 0038's Enforcement the
  crate-graph check and the review rule, and 0035 and 0037 the extension-point rule (the local
  AI review of #105).
- #98: the reviewer app approves a pull request's head once CI's AI review is clean.
