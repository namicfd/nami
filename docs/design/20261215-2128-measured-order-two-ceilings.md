# ADR-20261215-2128: Measured order-2 error ceilings

- Date: 2026-12-15
- Deciders: maintainer
- Amends: ADR-0042 (point 7)
- Summary: An order-2 error ceiling with no derivation may be 1.5 times the error of
  `reference`'s own independent implementation of the row's scheme, recorded in `thresholds.rs`
  with its provenance and re-measured by a test.

## Context

ADR-0042, point 7, puts every threshold in `crates/reference/src/thresholds.rs`, each with a doc
comment that derives it, and the file's module doc says: from theory, never from a solver's
output. M0b (`docs/exec-plans/active/m0b-higher-order/plan.md`) adds PLM with the minmod, van
Leer and MC limiters. Its error ceilings cannot all follow from theory:

- Fromm's scheme, PLM with the unlimited central slope, has a derived leading error term, but no
  closed form was found for a limited scheme's error. Minmod's slope is one of the one-sided
  differences over the whole profile, and MC and van Leer clip near the extrema.
- One ceiling cannot serve the three limiters. The plan measured error · N² at N = 256 of 15.6
  for minmod and 5.40 for MC with SSP-RK2, against Fromm's 2.76. A ceiling that admits minmod
  admits a scheme with twice Fromm's dispersion, so it would not catch "right order, wrong
  constant" in MC or van Leer (ADR-0007).

The plan's open question 4 asked the code owner. The code owner took its option (a) in the
ruling on the M0b plan, <https://github.com/namicfd/nami/pull/884#issuecomment-7749732693>:
"A policy ADR in `m0b-reference-checks`'s PR amending ADR-0042 point 7: an order-2 ceiling of
1.5× the error of `reference`'s own independent implementation of that row's scheme, with its
provenance recorded." This is that ADR.

## Decision

1. **ADR-0042, point 7, gains a second sentence.** Read it as: "Thresholds are Rust constants in
   `crates/reference/src/thresholds.rs`, each with a doc comment that derives it. There is no
   `thresholds.toml`. An error ceiling of formal order 2 for which no derivation exists may
   instead be measured: 1.5 times the largest L1 error · N² of `reference`'s own implementation
   of the row's scheme, on the reference's runs, rounded up, with its provenance recorded in the
   doc comment (the implementation, the runs, the date and the measured value)."
2. **The implementation is a control in `reference`.** It is written in `reference`'s tests,
   independently of `kernels` and the solver, and it shares no code with them beyond `base`. It
   is not the implementation under test.
3. **The control is anchored to theory.** Where its scheme has a relative with a derived
   leading error term, as PLM has Fromm, the same control code, with that relative's choice, is
   held to the derived term by a test, within the ceiling factor of 1.5 on either side. A bug
   in the control's shared code that takes the relative's error outside that factor of its
   derived term then fails that test. One that keeps it inside passes it: if a later change
   brings it in, rule 4's re-measurement fails when it moves a rounded ceiling, but one
   present when the ceilings were measured is not caught.
4. **The value is pinned.** A test re-measures each recorded ceiling from its control and
   compares it bitwise with the constant. A change that moves the control's error enough to
   move the rounded ceiling, or a new value of the constant, fails it.
5. **A derived ceiling wins.** Where a derivation exists or is found later, the ceiling is
   derived, and the measured one is removed in the same change.
6. **The rest of point 7 stands.** No other threshold may be measured, and no ceiling may be
   taken from the output of the code under test.

## Enforcement

- CODEOWNERS on `crates/reference/` (ADR-0008): a measured ceiling, its control and its test
  change only with the code owner's approval, like every threshold.
- The test `reference::thresholds::tests::measured_ceilings_match_their_controls` re-measures
  every measured ceiling (rule 4). `reference::thresholds::tests::the_fromm_controls_match_their_leading_terms`
  holds the PLM control within a factor of 1.5 of Fromm's derived error (rule 3).
- `xtask/tests/crate_graph.rs` checks that `reference` depends on nothing but `base` (rule 2).
- Rules 5 and 6 are left to the code owner's review: no check recognises a derivation.

## Consequences

- Each order-2 row has a tight ceiling of its own, and the check catches a scheme with twice the
  control's error, as the first-order ceiling catches twice upwind's diffusion.
- A measured ceiling states what `reference`'s implementation does, not what the method must
  do. A bug common to the control and the implementation under test, such as a misread of the
  limiter's formula in the plan, passes both. Rule 3 catches only the bugs in code that the
  control shares with its derived relative, and of those only the ones that take Fromm's
  error outside a factor of 1.5 of its derived term; the limiter functions themselves are
  checked by the control's unit tests and by the review.
- A ceiling depends on the reference's run protocol (profile, end time, resolutions, Courant
  number). A change to the protocol re-measures it, and the pinning test says so.

## Alternatives considered

- **Derived ceilings only** (the plan's option b). A limiter without a derivation runs no
  ceiling, so a "right order, wrong constant" bug in it goes uncaught. Rejected by the code
  owner.
- **One derived ceiling from the least accurate limiter** (option c). It catches only gross
  errors in MC and van Leer. Rejected by the code owner.
- **A ceiling measured from the solver's output.** The reference would then encode whatever
  the code under test does. Rejected: it is what ADR-0042, point 7, exists to rule out.

## Evidence

- The plan's measurements of error · N² at N = 256
  (`docs/exec-plans/active/m0b-higher-order/plan.md`, `m0b-reference-checks`), which
  `reference`'s control reproduces: 15.60 and 14.86 for minmod (the plan: 15.6 and 14.9), 6.915
  and 5.72 for van Leer (the plan: 6.92 and 5.72), 5.40 and 4.03 for MC, 2.76 and 1.97 for
  Fromm, with SSP-RK2 and SSP-RK3. The control's largest error · N² over N = 64, 128 and 256,
  which the ceilings use, is at N = 256 but for van Leer, at N = 128.
- Fromm's derived leading terms, 2.81 and 2.0 at t = 1/4 (`FROMM_ERROR_COEFFICIENT_SSP_RK2`,
  `FROMM_ERROR_COEFFICIENT_SSP_RK3` in `thresholds.rs`).
- The code owner's ruling on the M0b plan's open questions, linked above.
