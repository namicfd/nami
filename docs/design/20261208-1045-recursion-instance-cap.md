# ADR-20261208-1045: The recursion lint's instance bound is 2,048

- Date: 2026-12-08
- Deciders: maintainer
- Amends: ADR-0018 (The recursion lint: the bound on instances)
- Summary: `nami_recursion` reports a function whose search expands more than 2,048 function
  instances (`INSTANCES_PER_ROOT_MAX`), down from 100,000; the bound of 500 nested calls stays.
- Changed: 2026-12-23, #1122, ruled by the maintainer: the Context drops the freeze of ADRs, which
  ADR-20261222-1352 ended
- Changed: 2026-12-31, #1351, ruled by the maintainer: point 2, the Alternatives and the Evidence,
  the bound is no longer far above what the workspace's functions reach

## Context

ADR-0018 says: "The search is bounded at 100,000 instances and 500 nested calls per function;
a function whose search hits a bound is reported as one that cannot be shown to be free of
recursion."

At 100,000 instances, the cargo-gamma nightly could not test the depth bound. A mutant that
disables it (`depth == CALL_DEPTH_MAX` → `false`, `depth + 1` → `depth * 1` or `depth + 0`)
lets the search of a call whose generic arguments grow run on to the instance bound, which
takes minutes. The lint's test binary then times out before it reports a failure, and the
nightly counts a timeout as a survivor (#495, #577). A lower bound ends that search in seconds,
so the mutants fail.

## Decision

1. **ADR-0018, the recursion lint, "The search is bounded at 100,000 instances".** Read it as
   "The search is bounded at 2,048 instances (`INSTANCES_PER_ROOT_MAX` in
   `lints/src/recursion.rs`)". The rest of the sentence stands: the bound of 500 nested calls,
   and the report of a function whose search hits a bound.
2. **The bound is a tightening.** A function whose search reaches more instances is reported,
   so a lower bound reports more and lets nothing through that 100,000 reported. It is above
   what the workspace's functions reach (Evidence), but not far above: a test that runs many
   controls through generic checks can come near it without a cycle, and is then split. It is
   far above the roughly 500 instances of a chain as deep as the depth bound, so the depth
   bound still decides such chains.

## Enforcement

`nami_recursion` (`INSTANCES_PER_ROOT_MAX` in `lints/src/recursion.rs`), and the UI case
`lints/ui/recursion_instances.rs`, whose searches of exactly 2,048 instances, not reported, and
2,049, reported, fail if the bound changes.

## Consequences

- A function whose calls reach between 2,049 and 100,000 instances is now reported. No function
  of the workspace does (Evidence).
- The messages of the functions cut off at a bound name the new number.
- The search of a case cut off at the instance bound, such as `calls_wider` in
  `lints/ui/recursion_growth.rs`, ends after 2,048 instances instead of 100,000.

## Alternatives considered

- **Keep 100,000 and skip the depth-bound mutants.** They are not equivalent: the depth bound
  decides what is reported. ADR-20261204-1926 point 10 allows a skip only for an equivalent
  mutant.
- **Run the nightly's lint shards under nextest**, which reports a failed test before the
  binary ends. A change to the runner, for a bound that is not needed this large.
- **A bound just above the measured maximum.** A function that grows a little would then be
  reported at once; 2,048 was about three times the maximum when it was chosen, which left room.

## Evidence

- On 2026-12-08, a temporary log in the search over `cargo xtask dylint` of the workspace
  measured the most instances that a function reaches: about 705, at `xtask`'s
  `ratchet::cli::run`. 2,048 is about 2.9 times that.
- On 2026-12-31, the same log over `crates/` and `apps/`, which the lint now runs on, measured
  1,646, at `reference`'s
  `shallow_water::tests::every_smooth_control_passes_every_check_of_its_properties`. 2,048 is
  about 1.24 times that. Two Burgers control tests had reached 1,950 and 1,933 before they were
  split (#1349).
- With the bound at 2,048, a full cargo-gamma run on `lints/src/recursion.rs` kills every
  depth-bound mutant, with no timeout (#676).
