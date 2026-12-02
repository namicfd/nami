# ADR-20261202-1638: Guardrails stop honest mistakes

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Decision 2: a thread open only for a deliberate-evasion finding
  settles without a fix, point 3 below), ADR-20261129-1954 (its list of what settles a thread
  besides a fix gains that case), ADR-0022 (point 6: on a rule-path PR, such a thread also settles
  without a fix)
- Summary: Guardrails catch an agent's honest mistakes, not a malicious agent. A finding whose
  route needs an act whose only purpose is to defeat a check is a non-blocking suggestion: close
  the hole if it is cheap, else write it down as a known limit or file an issue. It still blocks
  where points 4 and 5 say: a PR that weakens, narrows, silences or removes a check, a PR that
  takes such a route itself, and a route for outsiders' input. An honest-mistake gap still blocks.

## Context

The checks, hooks and reviewers in nami exist because agents write most of the code and make
mistakes: they forget a rule, misread one, or do not see that their change breaks it. The
reviewers have also been asking whether a check holds against an agent that sets out to defeat
it, and blocking on every route they found: a symlink that points a path rule at another file, a
banned string assembled at run time, an exotic Cargo or YAML feature that a parser does not
know, two parsers that disagree on the same file.

Three PRs each spent several paid review rounds on such routes, and each reached the
maintainer: #248 (the Miri skip rule), #273 (the `ci` gate's YAML test) and #258 (the
comment-history rule). No honest agent would have taken any of the routes found. A check that
holds against a determined adversary is rarely possible, so these loops do not end by
themselves.

On 2026-12-02 the maintainer agreed in principle, through their supervisor session, that
guardrails protect against agents' honest mistakes, not against a malicious agent, with one
exception: untrusted external input. This PR is the proposal; its merge is the decision.

## Decision

1. **The threat is the honest mistake.** A guardrail is meant to stop an agent that is doing
   its task and following `AGENTS.md`, but gets something wrong. It is not meant to stop an
   agent that sets out to defeat it, and a check is not rejected for that reason alone.
2. **What counts as deliberate evasion.** Judge the route, not where it ends. A route round a
   check is deliberate evasion when it needs an act whose only purpose there is to defeat the
   check, which no agent doing its task in the usual way would take by accident: a symlink that
   points a path rule at another file, a banned string assembled at run time, an exotic Cargo or
   YAML feature, input made so that two parsers disagree. The route is deliberate even when it
   ends in a place the check does not look. If an ordinary change could reach the same place
   without such an act (a common spelling the rule does not match, a file that an ordinary
   change writes where the rule does not look, a usual Cargo or YAML form the parser misreads),
   that is an honest-mistake gap: a separate finding, to which this ADR does not apply.
3. **A deliberate-evasion finding does not block.** A reviewer reports it as a suggestion that
   names the route, and may propose a follow-up issue. The author closes the obvious, cheap
   holes in the same PR, and writes the rest down as known limits in the check's module doc, or
   in its ADR when the same PR adds that ADR, or files an issue (ADR-0021). An ADR on `main` is
   not edited for this (ADR-20261129-1613). Nobody loops on them. A thread that is open only
   for such a finding counts as settled once the reviewer confirms that it needs deliberate
   evasion.
4. **What still blocks.** Points 1 to 3 change only how a route that defeats a check on purpose
   is weighed, by the reviewer and by the author. Everything else holds in full:
   - an honest-mistake gap blocks as before, unless it is the short, known gap that
     ADR-20261129-1954 lets a filed issue settle;
   - a PR that weakens, narrows, silences or removes a check blocks as before (`AGENTS.md`,
     "When a check fails"), also when what it opens is a deliberate route;
   - a PR that itself takes such a route, to get its own change past a check, is working around
     the check, which `AGENTS.md` forbids: that blocks;
   - no existing check or trust rule is removed or loosened because of this ADR.
5. **External input stays untrusted.** Issues and comments by authors that ADR-0021 does not
   trust, and fork PRs, which the review does not run on (ADR-20261129-0635, Decision 2) and
   whose runs get no secrets (ADR-0023), are not an agent's mistake and may be hostile on
   purpose. Every trust rule for them stays (ADR-0021, ADR-0023, ADR-20261129-1954), and a
   finding that such input could reach or steer an agent, a review or CI blocks, even when the
   route is deliberate. This ADR loosens nothing for external input.

**Relation to ADR-20261129-1954.** That ADR settles a thread about an honest-mistake gap that
AGENTS.md allows for a short time during a migration, when its fix is filed and comes soon. This
ADR is about a different kind of finding: outside the cases of points 4 and 5, a
deliberate-evasion route does not block at all, needs no filed issue, and need not be closed
soon.

## Enforcement

- `AGENTS.md`, "Be pragmatic": one bullet, for authors.
- The reviewers' prompts: `.claude/skills/review-pr/ci.md` (steps 2 and 3, the CI review),
  `.claude/skills/review-pr/SKILL.md` (steps 4 and 6, the local review) and
  `.claude/agents/tigerstyle-reviewer.md` ("How to report"). No code in `xtask/src/review*`
  decides what blocks.
- Whether a route is deliberate is the reviewer's judgement against point 2. No check sees it.
- Writing a known limit down (point 3) has no mechanism: nothing checks that a check's module
  doc or new ADR names it. A filed issue is listed under `## Follow-up issues`, which
  `cargo xtask pr-body` checks. Either way the review's suggestion names the route.

## Consequences

- Reviews of new checks stop on findings an honest agent could not trigger, and those PRs need
  fewer rounds and less of the maintainer's time.
- A malicious agent can defeat checks by the routes left open. That is an accepted limit. The
  protected paths, the code owner's approval and the rulesets on `main` are unchanged.
- A reviewer may misjudge a route as deliberate. Point 2's test, whether the route needs an act
  whose only purpose is to defeat the check, keeps the line narrow, and an honest-mistake gap
  to the same place is still its own blocking finding.
- On a rule-path PR (ADR-0022), the reviewer app can now approve a rule-code edit after a thread
  settled as deliberate evasion, without a fix, as ADR-20261129-1954 already allows for its two
  cases. A PR that weakens a rule still blocks (point 4).
- A known limit that the author does not write down is seen only in the review's suggestion.

## Alternatives considered

- **Keep blocking on every evasion route.** Rejected: it costs paid rounds and the maintainer's
  time on #248, #273 and #258, and a check rarely holds against a determined adversary.
- **Let any gap pass with a note.** Rejected: honest-mistake gaps are what the guardrails are
  for, and ADR-20261129-1954 already says when one may wait.
- **Treat outsiders' text the same way.** Rejected: the repository is public, and an outsider can
  be hostile on purpose.

## Evidence

- #248, #273 and #258: several review rounds each on deliberate-evasion routes.
- The maintainer's agreement in principle of 2026-12-02, relayed through their supervisor
  session.
