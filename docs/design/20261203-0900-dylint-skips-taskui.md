# ADR-20261203-0900: The dylint lints skip taskui until the lints move to a newer nightly

- Date: 2026-12-03
- Deciders: maintainer
- Amends: ADR-20261201-2115 (point 1 and its Enforcement line: `just dylint` covers every app;
  point 4: the dylint nightly builds the pinned Zed revision; and the Consequences line on the
  dylint nightly), until `lints-nightly-port` merges
- Summary: `cargo xtask dylint`, and with it `just dylint`, leaves out the workspace member
  `taskui`, by name, because the lints' nightly cannot build gpui. Every other member, under
  `apps/` or not, is linted, but for `viewer` (ADR-20261217-0002, point 4). Clippy, tidy and the
  tests still cover `taskui`. The skip ends when `lints-nightly-port` moves the lints to a nightly
  that builds gpui.
- Changed: 2026-12-23, #1178, ruled by the maintainer: point 1 and its Enforcement, the skip list
  has no code owner, and a policy ADR for a longer one does (ADR-20261222-1353); the Summary too,
  the list also names `viewer` (ADR-20261217-0002)
- Changed: 2026-12-23, #1149, ruled by the maintainer: Enforcement of point 1, the name of the test,
  which now also pins the tools (ADR-20261223-0701)
- Changed: 2026-12-25, #1306, ruled by the maintainer: Enforcement, the skip has ended

## Context

ADR-20261201-2115 lets apps under `apps/` depend on gpui from one pinned Zed revision, and puts
them under xtask's rules, the dylint lints included: `just dylint` covers every app, and the
dylint nightly must build the pinned revision. It does not. The lints run on
`nightly-2026-08-20`, which cannot compile `gpui_macros`: that crate uses `str::trim_prefix`,
which is unstable there.

Moving the lints to a nightly that builds gpui did not work out without changing what they
report. On `nightly-2026-10-01` the lints build after a small port of three call sites, but 5
of their 15 UI cases change (#309): two from the compiler's own output, and three because the
new trait solver changes what `nami_recursion` and `nami_unbounded_for` see. Every candidate
nightly that builds gpui has the new solver.

The maintainer decided on #309 (2026-12-03), in a comment on
<https://github.com/namicfd/nami/issues/309>: "(b) now, (a) as the final goal. For now the lints
stay on the current nightly and `just dylint` skips `apps/`, so taskui can proceed without the
port. The goal remains (a): one nightly for the lints and the apps, for consistency across code
and tooling; the wider port is done properly later, without weakening any lint (in particular
`nami_recursion` under the new trait solver), with its own PR for the changed expected outputs."

This ADR writes that decision down as rules, narrower than its words: the lints skip the member
`taskui` by name, not all of `apps/` (see Alternatives considered). The maintainer decides on
the rules as written here by approving its pull request (ADR-20261129-1613).

## Decision

1. **`cargo xtask dylint` leaves out the workspace members that it names, and only those.** This
   ADR names one, `taskui`, the gpui app of the plan `tracking-view`, and ADR-20261217-0002, point
   4, added `viewer`. Neither the lints' nightly nor the dylint driver builds them or gpui. This is
   narrower than skipping all of `apps/`: a member the list does not name, under `apps/` or not, is
   linted, so a later app is skipped only by a change to that list. That is a change to this ADR's
   scope and loosens a check, so it needs a policy ADR (ADR-20261222-1353, point 2), which goes to
   the code owner like this one.
2. **The skip is written out, never tolerated.** It is the command's own arguments, which a
   test pins. A failure of the lints' nightly on gpui, or on any other member, still fails
   `just dylint`.
3. **The skip lasts until `lints-nightly-port` merges.** That task moves the lints to a nightly
   that builds gpui, fixes the lints' firings in `taskui`, empties the list, and restores
   ADR-20261201-2115's points 1 and 4 in full. If that task is released instead, the skip stays
   until the maintainer decides again on #309, which stays open as its tracker.
4. **The rest of ADR-20261201-2115 holds for `taskui`.** The root toolchain builds, tests and
   lints it with clippy and the workspace lints, and tidy checks it under the tooling scope.

## Enforcement

The skip has ended, as point 3 says: `lints-nightly-port` (#1306) moved the lints to a nightly that
builds gpui, and `xtask::dylint::tests::the_lints_run_on_the_apps` now pins that only the tools are
skipped. The lines below describe the time before.

- Point 1: `SKIPPED` in `xtask/src/dylint.rs` names the skipped members, and the command passes
  `--workspace` and one `--exclude <name>` for each. The test
  `xtask::dylint::tests::the_lints_skip_only_the_tools_taskui_and_viewer` pins the command word for
  word, and checks that in a workspace with them, another member under `apps/` and one outside it,
  the other two are linted. The file has no code owner: the reviewer app reviews a change to the
  list, and that it comes with its policy ADR (ADR-20261222-1353).
- Point 2: the same test; no step in `just dylint` or CI ignores the lints' exit code.
- Point 3: the task `lints-nightly-port` in `docs/exec-plans/active/tracking-view/` owns the
  change back, and #309 tracks it. No check enforces the end date.
- Point 4: `just clippy`, `just test` and `just tidy` run on the whole workspace, `taskui`
  included, in `just check` and CI.

## Consequences

- From this ADR's merge to the port's, the dylint lints do not run on `taskui`: no check
  rejects recursion (`nami_recursion`), naive float sums, unbounded `for` loops or the other
  dylint-only rules there. This is not a short gap: it lasts through the later taskui tasks and
  the rest of strict-rust and guardrails up to `recursion-cross-crate`. The port fixes whatever
  the lints then find in `taskui`.
- Clippy with the workspace lints, tidy and the tests still cover `taskui`. Its code is tooling,
  not numerics, and no nami crate depends on it.
- ADR-20261201-2115's Consequences line on the dylint nightly ("at least as new as the stable
  that the pinned Zed revision needs") does not hold until the port; the lints' nightly stays
  `nightly-2026-08-20`.

## Alternatives considered

- **(a) now: the wider port first** (#309). One nightly for the lints and the apps, but it
  re-blesses UI cases and decides how `nami_recursion` handles the new solver, which needs care
  and its own PR. The maintainer chose it as the final goal, not as a precondition.
- **Skip all of `apps/`,** as the decision's words say. Simpler, but a later app would then be
  unlinted without anyone deciding it; naming the members keeps every new app linted by default.
- **Let `just dylint` fail on `taskui`, or ignore its failure.** A red gate on every PR, or a
  check that hides real failures.

## Evidence

- #288 and #309: no nightly that builds gpui builds the lints with their UI cases unchanged;
  `nightly-2026-08-20` fails on `gpui_macros` (`str::trim_prefix`).
- On this ADR's branch, `just dylint` passes with the skip, and `cargo clippy --workspace
  --all-targets` and the tests build and run `taskui` with the root toolchain.
