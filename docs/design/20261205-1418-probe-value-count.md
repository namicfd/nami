# ADR-20261205-1418: The determinism probe checks whatever its test file checks

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-20261204-1031 (Evidence, "Determinism probe": "the same seven values in all six
  builds"): the seven values are what the probe held when that ADR was written, not a fixed
  number
- Summary: The determinism probe is `crates/kernels/tests/determinism.rs` with every check
  that file makes, in every build that ADR-20261204-1031 names; a PR that adds a check to it
  needs no amendment of ADR-20261204-1031.
- Changed: 2026-12-22, #1103, ruled by the maintainer: Enforcement, the gates run the probe in the
  release profile too
- Changed: 2026-12-25, #1283, ruled by the maintainer: Enforcement, the gate runs the probe in the
  dev and release profiles (ADR-20261222-1807)
- Changed: 2026-12-31, #1344, ruled by the maintainer: Enforcement, no macOS job
  runs the probe (ADR-20261231-1643)

## Context

ADR-20261204-1031 records, as evidence, that the probe gave "the same seven values in all six
builds". Issue #484 found that one of them, the advected state's compensated total, has the
same golden as the inputs' total, so conservation was checked only through a second copy of
the input golden. The fix adds a check; a fixed count in the ADR would make that check, and
each later one, a question of whether it needs an amendment. The maintainer decided on
2026-12-05, on #484, to add the check and to reword the ADR so that it does not fix the
probe's number of values, and later checks need no amendment.

## Decision

1. **The probe is its file.** The determinism probe is every check in
   `crates/kernels/tests/determinism.rs`, and every build that ADR-20261204-1031 names must pass
   all of them. Its count of seven values is evidence of the probe on 2026-12-04, not a limit.
2. **Adding a check needs no amendment of ADR-20261204-1031.** Whether it needs an ADR of its
   own is unchanged: ADR-0020 ("When an ADR is needed") and ADR-20261129-1613 (point 7) decide
   it. A check of a rule that an ADR or `TIGER_STYLE.md` already states, such as this PR's
   conservation check (ADR-0005; `TIGER_STYLE.md`, conservative flux-difference form), needs
   none. Changing or removing a check is not covered by this ADR.
3. **The advected total is checked against the inputs.** Besides its golden `ADVECTED_TOTAL`,
   the advection probe asserts that the bits of the advected state's compensated total equal
   those of `sum_compensated` over the inputs, computed in the test (#484). The flux
   differences telescope, so the total is conserved exactly in exact arithmetic and up to
   rounding in floating point: the bitwise equality is a property of the probe's inputs,
   Courant number, step count and operation order. A mismatch is never fixed with a tolerance
   or by editing the assertion alone.

## Enforcement

The gate runs the probe under Bazel in the dev and release profiles. No gate
runs it with cargo or in release-checked. The probe with cargo at `-Ctarget-cpu=x86-64` runs in no
gate: it is checked by hand. No mechanism counts the probe's checks; there is nothing to count
against.

## Consequences

The probe can grow without amending ADR-20261204-1031. ADR-20261204-1031's list of values stays as the record of
what was measured then.

## Alternatives considered

- **Keep a count in ADR-20261204-1031 and amend it with each new check.** Lost: every check
  would need an amendment, for no safeguard.
- **Leave the ADR as it is, and keep the new check out of the probe's named values.** Lost:
  the maintainer chose to be explicit. The new check is a plain `assert_eq!`, not a named
  `check`, but it is part of the probe all the same.

## Evidence

`cargo nextest run -p kernels --test determinism`: the four tests pass in the dev profile with
the added assertion; the advected total and the inputs' total are both `0x40e78207a453ded7`.
