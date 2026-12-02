# ADR-20261202-1638: Guardrails stop honest mistakes

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Decision 2: a thread open only for a deliberate-evasion finding
  settles without a fix, point 3 below)
- Summary: Guardrails catch an agent's honest mistakes, not a malicious agent. A finding that
  only an agent set on defeating a check would exploit is a non-blocking suggestion: close the
  hole if it is cheap, else name it as a known limit or file an issue. A gap an honest mistake
  can fall through still blocks, and outsiders' text stays untrusted.

## Context

The checks, hooks and reviewers in nami exist because agents write most of the code and make
mistakes: they forget a rule, misread one, or do not see that their change breaks it. The
reviewers have also been asking whether a check holds against an agent that sets out to defeat
it, and blocking on every route they found: a symlink that hides a file from a path rule, a
banned string assembled at run time, an exotic Cargo or YAML feature that a parser does not
know, two parsers that disagree on the same file.

Three PRs each spent several paid review rounds on such routes, and each reached the
maintainer: #248 (the Miri skip rule), #273 (the `ci` gate's YAML test) and #258 (the
comment-history rule). No honest agent would have taken any of the routes found. A check that
holds against a determined adversary is rarely possible, so these loops do not end by
themselves.

The maintainer decided on 2026-12-02, through their supervisor session, that guardrails protect
against agents' honest mistakes, not against a malicious agent, with one exception: untrusted
external input.

## Decision

1. **The threat is the honest mistake.** A guardrail is judged by whether it stops an agent
   that is doing its task and following `AGENTS.md`, but gets something wrong. It is not judged
   by whether it stops an agent that sets out to defeat it.
2. **What counts as deliberate evasion.** A route round a check is deliberate evasion when an
   agent would take it only to defeat the check: no agent doing its task in the usual way would
   write it by accident. The examples of the Context are such routes. A route that an ordinary
   change could take without meaning to, such as a common spelling the rule does not match, a
   file in a place the rule does not look, or a usual Cargo or YAML form the parser misreads, is
   an honest-mistake gap, and this ADR does not apply to it.
3. **A deliberate-evasion finding does not block.** A reviewer reports it as a suggestion, which
   may propose a follow-up issue. The author closes the obvious, cheap holes in the same PR, and
   states the rest as known limits, in the check's ADR or module doc, or files an issue
   (ADR-0021). Nobody loops on them. A thread that is open only for such a finding counts as
   settled once the reviewer confirms that it needs deliberate evasion.
4. **What still blocks.** This decides only how a reviewer weighs a route that defeats a check
   on purpose. Everything else holds in full:
   - a gap that an honest mistake can fall through blocks as before, unless it is the short,
     known gap that ADR-20261129-1954 lets a filed issue settle;
   - a PR that weakens, narrows or silences a check blocks as before (`AGENTS.md`, "When a
     check fails");
   - a PR that itself takes such a route, to get its own change past a check, is working around
     the check, which `AGENTS.md` forbids: that blocks;
   - no existing check or trust rule is removed or loosened because of this ADR.
5. **External input stays untrusted.** Text by authors that ADR-0021 does not trust, such as
   outsiders' issues and comments, and fork PRs, is not an agent's mistake and may be hostile on
   purpose. Every trust rule for it stays (ADR-0021, ADR-20261129-1954), and a finding that such input could reach or steer an agent, a review
   or CI blocks, even when the route is deliberate. This ADR loosens nothing for external input.

**Relation to ADR-20261129-1954.** That ADR settles a thread about an honest-mistake gap that
AGENTS.md allows for a short time during a migration, when its fix is filed and comes soon. This
ADR is about a different kind of finding: a deliberate-evasion route never blocks in the first
place, needs no filed issue, and need not be closed soon. Neither widens the other.

## Enforcement

- `AGENTS.md`, "Be pragmatic": one bullet, for authors.
- The reviewers' prompts: `.claude/skills/review-pr/ci.md` (steps 2 and 3, the CI review),
  `.claude/skills/review-pr/SKILL.md` (steps 4 and 6, the local review) and
  `.claude/agents/tigerstyle-reviewer.md` ("How to report"). No code in `xtask/src/review*`
  decides what blocks.
- Whether a route is deliberate is the reviewer's judgement against point 2. No check sees it.

## Consequences

- Reviews of new checks stop on findings an honest agent could not trigger, and those PRs need
  fewer rounds and less of the maintainer's time.
- A malicious agent can defeat checks by the routes left open. That is an accepted limit. The
  protected paths, the code owner's approval and the rulesets on `main` are unchanged.
- A reviewer may misjudge a route as deliberate. Point 2's test, whether an agent doing its task
  could write it by accident, keeps the line narrow, and the honest-mistake gaps still block.
- Known limits now sit in the checks' ADRs and module docs, or in issues, where the next agent can find them.

## Alternatives considered

- **Keep blocking on every evasion route.** Rejected: it costs paid rounds and the maintainer's
  time on #248, #273 and #258, and a check rarely holds against a determined adversary.
- **Let any gap pass with a note.** Rejected: honest-mistake gaps are what the guardrails are
  for, and ADR-20261129-1954 already says when one may wait.
- **Treat outsiders' text the same way.** Rejected: the repository is public, and an outsider can
  be hostile on purpose.

## Evidence

- #248, #273 and #258: several review rounds each on deliberate-evasion routes.
- The maintainer's decision of 2026-12-02, relayed through their supervisor session.
