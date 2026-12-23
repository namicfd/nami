# ADR-20261202-0814: The ratchet's fault matrix plants the other steps' findings together

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0022 (the fault-injection test of the ratchet's judge, which checks every pair of
  a failing step and a finding step)
- Summary: For each step that fails, the fault-injection test plants the findings of all other
  steps in one judge run instead of one run each, and asserts that planting them changes no
  step's route. The step's own finding and no finding keep runs of their own.
- Changed: 2026-12-22, #1103, ruled by the maintainer: Enforcement, the fault-injection test is four
  tests

## Context

The fault-injection test, the tests of `xtask::ratchet` whose names start with
`no_failed_step_drops_another_step_s_finding`, proves ADR-0022's claim that no failed step drops
another step's finding, and that the code owner's approval never turns a dropped finding into a
pass. It judged every pair of a failing step S and a finding step T separately, once with missing
evidence and once with a refused form: 13 × 13 × 2 runs, plus 13 for each of 7 failed `observe`
phases, about 430 judge runs at about 64 ms each in a debug build. The test, then a single one,
took 35 to 37 seconds locally, five times the next slowest test. It timed out at nextest's 120
seconds on the macOS gate (post-merge run 46819378840), and it was the long pole of the xtask
suite in every mutation run (#94, #207).

A planted finding acts only where its step reaches its body (`Verdict::reach`), and the failure
only in the failing step's reads (`Verdict::inject`). A finding of T ≠ S therefore changes a run
only if some other step reacts to findings it did not record itself. No step does today: the
review gate counts findings before and after its own body, and `settled` and the verdict line
ask only whether any finding is left.

## Decision

1. For each failing step S and each failure kind, the test judges three times: every step but S
   finds, each its own finding; S alone finds, then fails; nothing finds. For each failed
   `observe` phase it judges twice: every step finds; nothing finds.
2. In every run, each planted finding is kept exactly when its step is in the set and reached
   its body, S's failure is listed, and with the owner's approval the verdict fails or stays no
   verdict; a refused failure settles into a pass only when no finding is left.
3. The test asserts that the run with the other steps' findings planted takes the same route as
   the run with none: the same steps reach their bodies, the same skip them for the same reasons,
   and the same failures are listed. A step that reacts to another step's finding fails this
   assertion, and then the test plants that step's finding alone again, or this ADR is amended.

## Enforcement

The test itself (`xtask/tests/ratchet.rs`), with the route assertion of point 3. It is split into
four: the first half of the failing steps and the second, `.._second_half`, and the first and the
second half of the failing `observe` phases, `.._observing_first_half` and
`.._observing_second_half`. What this ADR asks of the test, it asks of the four together. The
fault-injection hook `Faults::find` is a set of steps, set only by the test.

## Consequences

- The test, still a single one, ran 92 judge runs instead of about 430: 13.7 seconds instead of 35
  to 37 locally, and the xtask suite on four cores took 31.8 seconds instead of 54.5.
- A finding of T ≠ S is never planted alone. If T's finding is dropped only when it is the only
  finding, the test does not see it. No code distinguishes one finding from several today.
- The run in which S alone finds is not route-checked against the run with none, since S
  reaching its body before failing is a different route by design.

## Alternatives considered

- **Keep one run per pair.** The test stays the slowest by far, and a slow runner times it out.
- **Plant the other steps' findings alone only in the `observe` phases** (about 6 seconds more).
  It keeps a cost for a case that the route assertion already guards.
- **Raise the test's timeout.** It hides the cost and leaves it in every mutation run.

## Evidence

- cargo-mutants on `ratchet.rs`, `ratchet/observations.rs` and `ratchet/carry.rs`, with nextest
  restricted to this test, before and after (#231): the old test catches 92 mutants, the new
  one 93. Every mutant the old one caught is caught, except `== → !=` in `Verdict::reach`,
  whose `==` the new hook replaces with `contains`. The six mutants that only this test catches
  in the whole suite are all caught. The new one also catches two `Step::name` mutants.
- Timings measured on the same base commit (3b92689), back to back (#231).
