# ADR-20261211-1816: The acceptance test of `ignore` reasons in `cfg_attr` keeps its real name

- Date: 2026-12-11
- Deciders: maintainer
- Amends: ADR-20261202-1021 (Enforcement, point 5: the acceptance test's name)
- Summary: Facts only, no rule changes: ADR-20261202-1021's point 5 is held by the acceptance
  test `ignore_reason_rule_fires_in_conditional_attributes`, not
  `ignore_reason_rule_fires_in_cfg_attr`.

## Context

ADR-20261202-1021, Enforcement, point 5, names the acceptance test of tidy's `ignore-reason`
rule for the `cfg_attr` form `ignore_reason_rule_fires_in_cfg_attr`. Tidy's `abbreviation`
rule rejects `cfg` in a name, so the task `bans-and-file-rules` (#614) wrote the test as
`ignore_reason_rule_fires_in_conditional_attributes`, in `xtask/src/tidy/rust_source.rs`. The
strict-rust plan and its `tasks.json` use that name. Issue #613 found the stale name. An ADR on
`main` is not edited (ADR-0000, point 4; ADR-20261129-1613, point 3), so this one amends it.

## Decision

This ADR changes no rule. In ADR-20261202-1021, Enforcement, point 5, "the acceptance test
`ignore_reason_rule_fires_in_cfg_attr`" now reads: the acceptance test
`ignore_reason_rule_fires_in_conditional_attributes`. The rest of point 5 stands.

## Enforcement

None new: this ADR changes no rule. The test it names runs in `just check`.

## Consequences

- An agent or reviewer who looks for point 5's acceptance test finds it by the name this ADR
  gives.
- Nothing in the checks changes.

## Alternatives considered

- **Editing ADR-20261202-1021 in place.** Rejected: an ADR on `main` is not edited beyond a
  `Superseded by` line, links and a mechanical change applied to every ADR
  (ADR-20261129-1613, point 3).
- **Renaming the test to match the ADR.** Rejected: the `abbreviation` rule rejects `cfg` in
  a name.

## Evidence

- #614 (e2ee58ed), which added `ignore_reason_rule_fires_in_conditional_attributes` to
  `xtask/src/tidy/rust_source.rs`.
- `docs/exec-plans/active/strict-rust/plan.md`, task `bans-and-file-rules`, and its
  `tasks.json`, which name the test so.
- #613, which found the stale name.
