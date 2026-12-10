# ADR-20261210-1343: Abbreviation reads underscore trait parameters

- Date: 2026-12-10
- Deciders: maintainer
- Amends: ADR-20261204-1501 (point 4, the item on a parameter that a trait declares as `_`;
  Enforcement, the issues that track point 4)
- Summary: `abbreviation` reads a parameter that a trait declares as `_` or `_name`, so
  ADR-20261204-1501, point 4, no longer lists that known limit (#461), and its Enforcement no
  longer names #461.

## Context

ADR-20261204-1501, point 4, lists as a known limit of the naming rules, accepted by the code
owner: "a parameter that a trait declares as `_` or with a leading `_` is named by the
implementation, which clippy's `renamed_function_params` allows, and `abbreviation` spares it
as a trait-implementation parameter, so a forbidden abbreviation there is not reported" (issue
#461). Its Enforcement, as ADR-20261210-0117 reads it, names #461 among the issues that track
point 4's fixes.

Pull request #787 fixed #461. `abbreviation` now reads every parameter of a trait's
implementation, and spares only a name that a trait outside the tree dictates, listed in
`DICTATED_PARAMETERS` (`xtask/src/tidy/tokens.rs`), where the file reaches that trait by its
full path. So a forbidden abbreviation in a parameter that the trait declares as `_` or `_name`
is reported, and the item names a gap that the code no longer has. Since ADR-20261129-1613, an
ADR on `main` changes only through a new ADR.

## Decision

1. **ADR-20261204-1501, point 4, the item on a parameter that a trait declares as `_`.** Read
   point 4 without it: the item that begins "a parameter that a trait declares as `_` or with a
   leading `_`" and ends "it is waived only because no nami code hits it" is no longer a known
   limit. The rest of point 4 stands.
2. **ADR-20261204-1501, Enforcement, point 4.** Read "issues #442, #770, #773, #774, #460,
   #461 and #462 track their fixes", as ADR-20261210-0117 reads it, as "issues #442, #770,
   #773, #774, #460 and #462 track their fixes". The rest stands.

## Enforcement

`Dictation` and `DICTATED_PARAMETERS` in `xtask/src/tidy/tokens.rs` decide which parameters of
a trait's implementation `abbreviation` spares; every other one is read. The tests
`abbreviation_reads_trait_parameters` and `dictation_reads_the_trait_s_full_path` and the
fixture `abbreviation.fires.fixture` pin it.

## Consequences

- No rule changes: this records what pull request #787 already did, which only tightened
  `abbreviation`.

## Alternatives considered

- **Leave point 4 as it is.** It would list as an accepted gap one that the code has closed.

## Evidence

- Issue #461, closed by pull request #787.
