# ADR-20261203-2242: ADR-0018 and ADR-20261129-1613 say what the recursion lint and point 7 do

- Date: 2026-12-03
- Deciders: maintainer
- Amends: ADR-0018 (Known gaps: the recursion lint's named calls), ADR-20261129-1613 (point 7:
  when a rule change needs a policy ADR; and which ADR amends ADR-0008)
- Summary: `nami_recursion` follows functions used as values, overloaded operators, inserted
  derefs and drops; what it misses is listed in its module doc. A change that reverses or narrows
  an earlier decision needs a policy ADR; a check for a rule already written down needs none.
  ADR-20261129-0742, not ADR-20261129-1613, amends ADR-0008's approval of ADRs.

## Context

Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR. Two ADRs say things
that are no longer true, or say more than was decided. Each was filed as an issue when it was
found:

- **ADR-0018**, Known gaps, says: "The recursion lint follows named calls only. It does not see
  a call through `dyn`, a function pointer or an `Fn` bound, a function passed by name, or the
  calls the compiler inserts for overloaded operators, indexing, deref and `Drop`." Since then
  `nami_recursion` has learnt to report calls through a function used as a value, overloaded
  operators (`Index::index` included), inserted derefs and the `Drop` impls that a drop runs.
  A call through `dyn` into the impls behind it, and one through a stored function pointer, are
  still not seen (#349). ADR-20261203-1946 point 2 did the same for the float-reduction lint:
  it points to the lint's module doc, so that the ADR does not go stale with the lint.
- **ADR-20261129-1613**, point 7, says "A rule change needs a policy ADR". ADR-0020 ("When an
  ADR is needed") and AGENTS.md ("A check for a rule that is already written down needs no
  ADR") ask for one only when a change reverses or narrows an earlier decision. Read literally,
  point 7 makes every new check need an ADR. Its last sentence shows what it meant to change:
  the ADR "with status `Proposed`" of ADR-0015 and ADR-0020 becomes a policy ADR. The trigger
  was not meant to widen (#133, item 2).
- **ADR-20261129-1613**, point 1, says that a technical ADR is decided by the approval that
  merges it. ADR-0008 says "Humans approve guardrails, references, ADRs". The amendment that
  lets a technical ADR merge without a human is ADR-20261129-0742's, whose Amends line names
  ADR-0008, but ADR-20261129-1613 does not say so, and its pull request (#130) described it as
  its own (#133, item 1).

## Decision

1. **ADR-0018, Known gaps, the bullet "The recursion lint follows named calls only".** Read it
   as: "`nami_recursion` follows a call to a function by its path, whether it is called or used
   as a value, a method call, an operator that resolves to a trait method, a deref that the
   compiler inserts, and the `Drop` impls that a drop runs. It does not follow a call through
   `dyn Trait` into the impls behind it, nor a call through a function pointer or an `Fn` bound
   to a function that the calling function did not name. What else it misses is listed under
   Known gaps in its module doc (`lints/src/recursion.rs`)."
2. **ADR-20261129-1613, point 7.** Read its first sentence, "A rule change needs a policy ADR,
   not a `Proposed` one", as: "A change that reverses or narrows an earlier decision needs a
   policy ADR, not a `Proposed` one (ADR-0020, 'When an ADR is needed'). A check for a rule
   that an ADR or `TIGER_STYLE.md` already states needs no ADR." Read its second sentence, "An
   agent that changes a rule writes a policy ADR", as "An agent whose change needs an ADR
   writes a policy ADR". The rest of point 7 stands.
3. **ADR-20261129-1613 does not amend ADR-0008.** ADR-20261129-0742 amends it: a technical ADR
   lives outside the code-owned `docs/design/` and merges on the approval that merges any
   change. Point 1's "a technical ADR is decided by the approval that merges it
   (ADR-20261129-0742)" rests on that amendment.

## Enforcement

No new mechanism. Each point states what an existing one already does:

- Point 1: `nami_recursion` and its UI cases (`lints/src/recursion.rs`, `lints/ui/`).
- Point 2: review, as for ADR-0020 ("When an ADR is needed"), which no check enforces.
- Point 3: CODEOWNERS on `docs/design/` and none on `docs/decisions/` (ADR-20261129-0742).

## Consequences

- ADR-0018 and ADR-20261129-1613, read with this one, say what binds on these points.
- AGENTS.md says the same in the same pull request: rule 4 drops its sentence on code written
  before ADR-0043's layout, which read as leave to keep the forms ADR-0043 replaced, and rule 9 names the tools that ADR-0034, ADR-0041 and ADR-0042 add
  to ADR-0001's list (#133, items 3 and 4).

## Alternatives considered

- **Edit the two ADRs in place.** ADR-20261129-1613, point 3, forbids it.
- **List every gap of the recursion lint in ADR-0018.** It would go stale again with the next
  change to the lint, as the old bullet did.
- **One ADR per issue.** Two code-owner approvals for a few sentences.

## Evidence

- Issues #133 and #349, filed by `nami-agent[bot]`.
- Point 1: the module doc of `lints/src/recursion.rs` on `main` (the kinds of call it reads, and
  its Known gaps), and the lint's row in `cargo xtask rules`.
- Point 2: ADR-0020, "When an ADR is needed": "A check for a rule that an ADR or
  `TIGER_STYLE.md` already states needs no new ADR … A change that reverses or narrows an
  earlier decision needs an ADR".
- Point 3: ADR-20261129-0742's Amends line, "ADR-0008 (its 'Decisions' line)".
