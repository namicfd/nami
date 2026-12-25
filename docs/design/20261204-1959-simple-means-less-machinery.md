# ADR-20261204-1959: Simple means less machinery

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0009 (its plan for `cargo mutants --in-diff` on each PR to become blocking once
  it reliably fits the gate's budget: it becomes blocking on every PR only if it becomes very
  cheap, point 5)
- Summary: Take the simplest design that works. Build nothing special to soften a failure:
  let it fail hard, with one plain switch back. Caches are optimisations, old and new do not
  run side by side to save resources, and an expensive check does not run on every PR. A
  reviewer does not ask for such machinery, and a PR that adds it gets a finding.
- Changed: 2026-12-23, #1123, ruled by the maintainer: Consequences, no mutation testing runs on a
  pull request (ADR-20261204-2002)
- Changed: 2026-12-25, #1310, ruled by the maintainer: points 6 and 8, a loosening
  that the PR declares does not block (ADR-20261202-1638, point 7)

## Context

AGENTS.md ("Be pragmatic") already asks agents to take the simplest path to the goal. In
practice designs and reviews still grew machinery to soften failures: quiet skips, shadow or
side-by-side runs, trial periods and extra toggles. Reviewers asked for more of it, and each
request cost a review round and often the maintainer's time.

On 2026-12-04 (about 01:15 UTC) the maintainer asked, through their proxy, to make a set of
principles durable for every agent and the CI reviewer, "so reviewers stop asking for extra
machinery". In their words: "the simple solution is to not build anything special and just
let it fail hard and flip the toggle". On expensive per-PR checks they said, about the runs of
PR #356: "let's please kill 356 and wait until per-PR mutation checks were turned off. this
is crazy."

## Decision

These are the maintainer's decisions of 2026-12-04:

1. **Pragmatic over thorough.** Prefer the simplest thing that works. Small, related issues
   may share one PR (ADR-20261203-1940 point 7, as amended by ADR-20261204-1631), and small,
   related plan tasks may be merged into one task in the plan, on its point 6's conditions.
2. **Simple means less machinery, not quieter failure.** Do not build special-case logic to
   soften a failure: no quiet skips, shadow or side-by-side runs, trial periods or extra
   toggles. Let it fail hard, and keep one plain switch or fallback to go back.
3. **Caches and the like are optimisations.** Without them everything still works, only
   slower. Nothing may depend on a cache for being correct.
4. **Do not run old and new side by side** when the goal is to save resources. Switch over,
   and keep the switch back.
5. **An expensive check, such as mutation testing, does not run on every PR** unless it
   becomes very cheap. This applies to new checks and to changes of existing ones. So the
   per-PR `cargo mutants --in-diff` of ADR-0009 does not become a blocking check on every PR
   just because it fits the gate's budget (amends ADR-0009).
6. **Guardrails protect against honest mistakes, not malicious agents.** A hypothetical
   evasion route is a non-blocking note. This restates ADR-20261202-1638, which keeps all
   its blocking cases: a route that the PR's own diff takes or adds, an honest-mistake gap, an
   undeclared loosening and a route for outsiders' input still block.
7. **Reviewers do not ask for such machinery.** A review does not block on, or suggest, a
   quiet skip, shadow run, trial period, extra toggle or side-by-side run to soften a
   failure, or a new expensive check on every PR, and treats a PR that adds one as a finding.
8. **None of this relaxes a blocking case.** Points 1 to 7 do not relax the non-negotiables,
   the rules in AGENTS.md's "When a check fails" or ADR-20261202-1638's blocking cases
   (points 4 to 6). Failing hard means a check fires, never that one is silenced: a skip or
   toggle that silences a check, weakens it or skips a test still blocks, unless the PR
   declares it as a loosening (ADR-20261202-1638, point 7). A finding
   that is a blocking case still blocks whatever its fix; point 7 only removes its request for
   such machinery.

## Enforcement

Review only: whether a design is the simplest that works is a judgement.

- `AGENTS.md` ("Be pragmatic") states points 1 to 6 for every agent; its Workflow section
  already says when small, related changes share a PR (point 1).
- The reviewer's prompts state points 7 and 8: `.claude/skills/review-pr/ci.md` for the CI
  review and `.claude/skills/review-pr/SKILL.md` for the local one.
- The `chief-of-staff` skill applies them when it briefs agents and decides
  (`.claude/skills/chief-of-staff/SKILL.md`, "Decide or ask").

## Consequences

- Fewer review rounds spent on machinery, and designs with fewer moving parts.
- A failure is louder until someone flips the switch back. That is the intended trade.
- This ADR changes no check. ADR-20261204-2002 removed both kinds of per-PR mutation testing: the
  advisory `mutants` workflow, which ran on every pull request, and the `ratchet`'s mutation proof of
  a rule-path diff.
- ADR-0011 plans its `owner_paths` check as "advisory at first, then blocking". That plan
  stays until a change of its own. A new check is switched on blocking, with one switch
  back, not through an advisory trial period (point 2).

## Alternatives considered

- **Leave "Take the simplest path to the goal" alone.** It was already in AGENTS.md, and
  reviewers still asked for machinery: the line did not say what simple rules out.
- **A check for machinery.** No mechanical test tells a needed switch from an extra one.

## Evidence

- The maintainer's request and words of 2026-12-04, relayed by their proxy, quoted in Context.
- ADR-20261202-1638: its evasion rules (points 2 to 5) and its blocking cases (points 4 to
  6), which point 6 restates.
