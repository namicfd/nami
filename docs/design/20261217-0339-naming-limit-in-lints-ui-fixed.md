# ADR-20261217-0339: The naming limit in `lints/ui/` is fixed

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261204-1501 (point 4, the item on `lints/ui/`, and the code owner's clause on
  the short names in `lints/ui/`; Enforcement, the issue that tracks that item), as
  ADR-20261210-1343 reads them; ADR-20261210-1343 (Enforcement, the `lints/` item)
- Summary: issue #795 is fixed, so ADR-20261204-1501, point 4, drops the item on `lints/ui/`,
  where clippy's `renamed_function_params` and `min_ident_chars` now run through
  `cargo xtask ui-clippy` in `just clippy` and `//lints:ui_clippy`; the code owner's clause
  on the short names in `lints/ui/` goes with it, and neither its Enforcement nor
  ADR-20261210-1343's names #795.

## Context

ADR-20261204-1501, point 4, lists known limits of the naming rules, accepted by the code
owner, each with its issue. ADR-20261210-1343, points 2, 4 and 5, narrowed its item on
`lints/` to `lints/ui/`: the UI cases there are no target of the `nami_lints` crate, so
clippy did not run on them, and a short name such as `n` in `lints/ui/recursion_drop_growth.rs`
was not reported. Issue #795 tracked the fix.

Pull request #925 fixed #795. `cargo xtask ui-clippy` (`xtask/src/ui_clippy.rs`) compiles
each case in `lints/ui/` with clippy-driver, with the flags of its `// compile-flags:` line,
and fails when a lint of the `[lints.clippy]` table of `lints/Cargo.toml`, `min_ident_chars`
and `renamed_function_params`, reports in it. `just clippy` runs it last, on rustup's
clippy-driver of the nightly that `lints/rust-toolchain.toml` pins, and the genrule
`//lints:ui_clippy` runs it with the Bazel toolchain's, under `--config=dylint`, which
`bazel/check.sh` and `bazel/check-full.sh` build. The same pull request renamed the short
names it found, such as `n` to `depth` in `lints/ui/recursion_drop_growth.rs`.

So the item names a gap that the code no longer has. Since ADR-20261129-1613, an ADR on
`main` changes only through a new ADR.

## Decision

1. **ADR-20261204-1501, point 4, the item on `lints/ui/`.** Read point 4 without it: the
   item that begins "in `lints/ui/`, whose UI cases `dylint_testing` compiles with the dylint
   driver" and ends "the code owner's decision of 2026-12-05 below);", as ADR-20261210-1343,
   point 2, reads it, is no longer a known limit.
2. **ADR-20261204-1501, point 4, the code owner's decision of 2026-12-05.** Read it without
   the clause "; and that the short names in `lints/ui/` (#795), which nami code does use, are a
   known limit too", as ADR-20261210-1343, point 4, reads it. The rest of that decision
   stands.
3. **ADR-20261204-1501, Enforcement, point 4.** Read "issues #770, #773, #774, #794 and #795
   track their fixes: #794 the rest of the type-alias limit, which pull request #769 left
   recorded in the `callbacks-last` row when it closed #442, and #795 the rest of the `lints/`
   limit, which pull request #755 left when it closed #460 and #462", as ADR-20261210-1343,
   point 5, reads it, as "issues #770, #773, #774
   and #794 track their fixes: #794 the rest of the type-alias limit, which pull request #769
   left recorded in the `callbacks-last` row when it closed #442".
4. **ADR-20261210-1343, Enforcement, the `lints/` item.** Read "the `[lints.clippy]` table of
   `lints/Cargo.toml`, which `just clippy` and `//lints:clippy` apply to `lints/src`; issue
   #795 tracks `lints/ui/`" as "the `[lints.clippy]` table of `lints/Cargo.toml`, which
   `just clippy` and `//lints:clippy` apply to `lints/src`, and `cargo xtask ui-clippy` and
   `//lints:ui_clippy` to `lints/ui/`".

The rest of point 4, of its Enforcement and of ADR-20261210-1343 stands.

## Enforcement

- `cargo xtask ui-clippy` (`xtask/src/ui_clippy.rs`), the last line of `just clippy`, and
  its genrule `//lints:ui_clippy` in `lints/BUILD.bazel`, which `bazel/check.sh` and
  `bazel/check-full.sh` build: it applies the `[lints.clippy]` table of `lints/Cargo.toml`,
  configured by `clippy.toml`, to every case in `lints/ui/`. A case that does not compile
  hides its names from clippy, so the command fails on one unless `NOT_COMPILING` in that
  module lists it, and on a listed case that compiles; the one listed today,
  `test_gate_malformed_cfg.rs`, is the input of a UI test that expects the compiler's error.
  Tidy's naming rules read `lints/ui/` as before.

## Consequences

- No rule changes: this records what pull request #925 already did, which only tightened the
  checks.

## Alternatives considered

- **Leave point 4 as it is.** It would list as an accepted gap one that the code has closed.

## Evidence

- Issue #795, closed by pull request #925.
- Issue #922, which found that the record still said the limit held.
