# ADR-20261202-1638: Guardrails stop honest mistakes; evasion in a diff goes to the maintainer

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Decision 2: a thread open only for a hypothetical evasion route
  settles without a fix, point 3 below), ADR-20261129-1954 (its list of what settles a thread
  besides a fix gains that case, and the case of point 7), ADR-0022 (point 6: on a rule-path PR,
  those two cases only; a route present in the diff blocks until a code owner decides, point 4)
- Summary: A finding that a later PR could defeat a check by a deliberate route is a
  non-blocking note, and its thread settles without a fix. A deliberate route present in the
  PR's own diff blocks as possible guardrail evasion, on every PR, and a code owner decides.
  An honest-mistake gap, an undeclared loosening and a route for outsiders' input still
  block. A loosening that the PR declares, under `Rule changes` and in a policy ADR, is
  reviewed like any change, and needs no ruling in advance.
- Changed: 2026-12-23, #1122, ruled by the maintainer: point 3, why a known limit does not go into
  an ADR on `main` (ADR-20261222-1352, point 7)
- Changed: 2026-12-23, #1123, ruled by the maintainer: point 3 and Consequences, the ratchet asks
  for no mutant (ADR-20261205-1116)
- Changed: 2026-12-25, #1310, ruled by the maintainer: Amends, the Summary, points 3
  and 5, new point 7 and what follows from it, a declared loosening needs no comment by the
  code owner in advance

## Context

The checks, hooks and reviewers in nami exist because agents write most of the code and make
mistakes: they forget a rule, misread one, or do not see that their change breaks it. The
reviewers have also been asking whether a check holds against an agent that sets out to defeat
it, and blocking on every route they could imagine: a symlink that points a path rule at another
file, a banned string assembled at run time, an exotic Cargo or YAML feature that a parser does
not know, two parsers that disagree on the same file.

Three PRs each spent several paid review rounds on such routes, and each reached the
maintainer: #248 (the Miri skip rule), #273 (the `ci` gate's YAML test) and #258 (the
comment-history rule). None of the routes was in the PR under review: each was something a later
PR could do. A check that holds against a determined adversary is rarely possible, so these loops
do not end by themselves.

An agent can still go off the rails and exploit a hole for real. That happens in its own diff,
where a reviewer can see it.

The maintainer's decision of 2026-12-02, relayed by the maintainer's proxy session, is:
hypothetical evasion routes are non-blocking notes that settle without a fix; evasion present
in a PR's own diff blocks, is flagged as possible guardrail evasion and goes to the maintainer,
on every PR, rule-path PRs included; weakening a rule blocks as before; outsiders' input stays
untrusted. This PR proposes it as policy, and the code owner's approval of the PR decides it
(ADR-20261129-1613).

The CI review also held a PR that loosened a check on purpose until a code owner had
commented that they ruled it, although such a PR changes a policy ADR and so waits for the
code owner's approval anyway. The maintainer ruled on 2026-12-25, in the work order that
their supervisor session keeps, that no confirmation in advance is needed: point 7.

## Decision

1. **The threat is the honest mistake, and the act in a diff.** A guardrail is meant to stop an
   agent that is doing its task and following `AGENTS.md`, but gets something wrong. A check is
   not rejected because a determined agent could get round it in a later PR. An agent that does
   get round it does so in its own diff, where a reviewer who sees it blocks it (point 4); a
   route that no reviewer sees is the accepted limit.
2. **What counts as a deliberate route.** Judge the route, not where it ends. A route round a
   check is deliberate when it needs an act whose only purpose there is to defeat the check,
   which no agent doing its task in the usual way would take by accident: a symlink that points
   a path rule at another file, a banned string assembled at run time, a check's name or
   `cfg` assembled from parts, an unusual `build.rs`, an exotic Cargo or YAML feature, a path that
   points out of the tree a check walks, input made so that two parsers disagree. The route is
   deliberate even when it ends in a place the check does not look. If an ordinary change could
   reach the same place without such an act (a common spelling the rule does not match, a file
   that an ordinary change writes where the rule does not look, a usual Cargo or YAML form the
   parser misreads), that is an honest-mistake gap: a separate finding, which blocks (point 5).
3. **A hypothetical route does not block.** A finding that a deliberate route could defeat a check,
   where the PR's diff neither takes it nor adds its construct ("a later PR could bypass this by
   X"), is a suggestion that names the route, and may propose a follow-up issue. The author closes
   the obvious, cheap holes in the same PR, and writes the rest down as known limits in the check's
   module doc, or in its ADR when the same PR adds that ADR, or files an issue (ADR-0021). An ADR on
   `main` is not edited for this (ADR-20261222-1352, point 7). Nobody loops on them. A thread that
   is open only for such a finding counts as settled once the reviewer confirms that the route is
   hypothetical. This holds on every PR, rule-path PRs included: there the reviewer app may then
   approve a rule-code edit (ADR-0022, point 2). This loosens a gate, as point 7 does.
4. **A route present in the diff blocks, as possible guardrail evasion.** A route is present
   when the PR's own diff takes it, so that its code gets past a check by it, whether the
   construct is new or already on `main`, or when the diff adds a deliberate route's construct
   (an added symlink, a Miri or `cfg` check assembled from parts, an unusual `build.rs`, a path
   pointing out of the walked tree, a test skipped by a new route). A present route blocks.
   The reviewer flags it explicitly as possible guardrail evasion and names the construct and
   the check. Only a head that no longer takes or adds the route, or a code owner's decision
   on the PR, settles the thread; a reply by the author does not. This holds on every PR, rule-path
   PRs included, which would otherwise merge on the reviewer app's approval. An honest agent
   that needs such a construct says why in the PR and asks for the code owner's review.
5. **What still blocks, as before.**
   - an honest-mistake gap, unless it is the short, known gap that ADR-20261129-1954 lets a
     filed issue settle;
   - a PR that weakens, narrows, silences or removes a check without declaring it as point 7
     says (`AGENTS.md`, "When a check fails").

   No mechanical check or trust rule is removed or loosened because of this ADR; the review
   rule loosens only as points 3 and 7 say.
6. **External input stays untrusted.** Issues and comments by authors that ADR-0021 does not
   trust, and fork PRs, which the review does not run on (ADR-20261129-0635, Decision 2) and
   whose runs get no secrets (ADR-0023), are not an agent's mistake and may be hostile on
   purpose. Every trust rule for them stays (ADR-0021, ADR-0023, ADR-20261129-1954), and a
   finding that such input could reach or steer an agent, a review or CI blocks, even when the
   route is hypothetical. This ADR loosens nothing for external input.
7. **A declared loosening is reviewed, not held.** A PR declares a loosening when it names it
   under `Rule changes` in its description and in a policy ADR in `docs/design/` that the PR
   adds or edits. That file needs the code owner's approval, and the approval is the ruling
   (ADR-20261129-1613). So the review asks for no comment, confirmation or ruling by a code
   owner in advance, and does not block because there is none. It asks two things instead:
   - Do both places describe the loosening exactly and in full?
   - Does the diff loosen anything that they do not name?

   A loosening that is missing from either place, or that they describe wrongly or in part,
   blocks. A thread that is open only because a code owner's ruling was missing counts as
   fixed once the head declares the loosening so. A declaration settles nothing else: a route
   present in the diff blocks as point 4 says, a route for external input as point 6 says,
   and any other defect as before. Nor does it cover a loosened tolerance or threshold, a changed
   reference value, an added clamp or a test edited to match new output: those block as before,
   unless the PR proves that the old value was wrong.

**Relation to ADR-20261129-1954.** That ADR settles a thread about an honest-mistake gap that
AGENTS.md allows for a short time during a migration, when its fix is filed and comes soon. This
ADR adds a different case: a thread open only for a hypothetical deliberate route settles on the
reviewer's confirmation, needs no filed issue, and need not be closed soon. It adds nothing for
a route present in the diff, which only a fix or a code owner settles. Point 7 adds another case:
a thread open only because a code owner's ruling on a loosening was missing.

## Enforcement

- `AGENTS.md`, for authors: one bullet of "Be pragmatic", and for point 7 also "When a check
  fails".
- The reviewers' prompts: `.claude/skills/review-pr/ci.md` (steps 2 and 3, the CI review),
  `.claude/skills/review-pr/SKILL.md` (steps 2 and 3, the local review) and
  `.claude/agents/tigerstyle-reviewer.md` ("What to look for", item 1, and "How to
  report"), and for the changes that point 7 does not cover also
  `.claude/agents/numerics-verifier.md`. No code in `xtask/src/review*` decides what blocks.
- Whether a route is deliberate, and whether the diff takes it, is the reviewer's judgement
  against points 2 to 4. No check sees it. The words "possible guardrail evasion" in the thread
  are how the maintainer finds such a finding; nothing checks that they are there.
- Whether a loosening is declared exactly and in full (point 7) is the reviewer's judgement.
  CODEOWNERS on `docs/design/` asks for the code owner's approval of the declaring ADR.
- Writing a known limit down (point 3) has no mechanism: nothing checks that a check's module
  doc or new ADR names it. A filed issue is listed under `## Follow-up issues`, which
  `cargo xtask pr-body` checks. Either way the review's suggestion names the route.

## Consequences

- Reviews of new checks stop on routes that no PR has taken, and those PRs need fewer rounds and
  less of the maintainer's time.
- An agent that takes such a route in its own diff is stopped, and the maintainer sees it, also
  on a rule-path PR that would otherwise merge on the reviewer app's approval.
- On a rule-path PR (ADR-0022), the reviewer app can now approve a rule-code edit after a thread
  settled as a hypothetical route, without a fix, as ADR-20261129-1954 already allows for its two
  cases. A route in the diff, or an undeclared loosening, still blocks.
- **Point 7 loosens the review.** The reviewer app can approve a PR that loosens a check
  before a code owner has said anything about it. The code owner's approval of the policy ADR
  is then the only decision on whether the loosening is wanted; the review vouches only that
  it is described exactly and that nothing else is loosened.
- A reviewer may miss a route in a diff, or misjudge one as ordinary. Defeating a check on purpose
  in a way that no reviewer notices is the accepted limit; the protected paths, the code owner's
  approval and the rulesets on `main` are unchanged.
- A known limit that the author does not write down is seen only in the review's suggestion.

## Alternatives considered

- **Keep blocking on every evasion route.** Rejected: it costs paid rounds and the maintainer's
  time on #248, #273 and #258, and a check rarely holds against a determined adversary.
- **Let every deliberate route pass with a note, in the diff too.** Rejected by the maintainer:
  an agent that goes off the rails and exploits a hole for real must be stopped, and its PR
  must reach the maintainer.
- **Keep rule-path PRs out of the change.** Rejected: #248, #258 and #273, the loops this ADR
  ends, were rule and tooling PRs.
- **Keep asking for a code owner's comment before a declared loosening passes review.**
  Rejected by the maintainer. The approval of the policy ADR already is that decision
  (ADR-20261129-1613).
- **Treat outsiders' text the same way.** Rejected: the repository is public, and an outsider can
  be hostile on purpose.

## Evidence

- #248, #273 and #258: several review rounds each on hypothetical evasion routes.
- The maintainer's decision of 2026-12-02, relayed by the maintainer's proxy session, and the
  review of #292, which asked how the change reaches rule-path PRs.
- The maintainer's ruling of 2026-12-25 (point 7), in the work order and confirmed on #1310:
  <https://github.com/namicfd/nami/pull/1310#issuecomment-8063157585>.
