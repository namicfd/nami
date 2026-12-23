# ADR-20261206-0045: target-cfg covers nami's crates

- Date: 2026-12-06
- Deciders: maintainer
- Amends: ADR-0033 (point 10, `target-cfg`)
- Summary: Under `crates/`, a platform condition (a name that starts with `target_`, or `unix`
  or `windows`) in a `cfg`, `cfg_attr`, `cfg!` or `cfg_select!` appears only in
  `crates/kernels/src/math.rs`, except that `crates/solver/src/build_fields.rs` records the
  build's target features as `("name", cfg!(target_feature = ..))` entries of the array that
  initialises its `const FEATURES`. `apps/`, `xtask/` and `lints/` are not covered.
- Changed: 2026-12-23, #1122, ruled by the maintainer: the Context, point 4 and an alternative,
  `cpu_flags` is in a checkpoint's index, since outputs have no header (ADR-20261217-0001)

## Context

ADR-0033, point 10, decides "`target-cfg`: `cfg(target_*)` only in `kernels::math`, the one place
where platform differences may be handled (ADR-0005)". ADR-0005's reason is that nami's results
are bitwise identical across platforms.

Building the rule (task `literal-and-cfg-forms`, #572) found three places where the point's words
and its reason part:

- **Tools branch on the platform for reasons that touch no result.**
  - `apps/taskui/src/headless.rs` picks gpui's headless platform per operating system.
  - `xtask/src/ratchet/tree.rs` and `xtask/tests/ratchet.rs` accept a macOS-only error code
    under `cfg!(target_os = "macos")`.
  - `xtask` has several `#[cfg(unix)]` items.

  A tool's output is not a nami result.
- **A checkpoint records the build's CPU features.** `crates/solver/src/build_fields.rs` gathers
  them for every checkpoint's index (ADR-0041, point 6). It reads each one with
  `cfg!(target_feature = ..)` in its `FEATURES` table. The only use of the recorded values,
  `BuildFields::current`, selects the names of the enabled features for `cpu_flags` in that
  index: it writes metadata and changes no result.
- **`target_*` is not every platform condition.** `cfg(unix)` and `cfg(windows)` mean
  `target_family = ..`, and `cfg_select!` branches on the same conditions without a `cfg`
  attribute.

## Decision

1. **`target-cfg` covers `crates/`.** `apps/`, `xtask/` and `lints/` are left alone, since a
   tool's output is not a nami result.
2. **A platform condition is a name that starts with `target_`, or `unix` or `windows`.** It
   counts in a `cfg(..)` or `cfg_attr(..)` attribute, in a `cfg!(..)`, and in the condition of
   each arm of a `cfg_select!`.
3. **`crates/kernels/src/math.rs` is the one place where a platform difference may be handled,**
   as ADR-0033 says.
4. **`crates/solver/src/build_fields.rs` may write `target_feature` in a `cfg!(..)` that is an
   entry of its `FEATURES` table:** a `("name", cfg!(..))` element of the array `[..]` that
   initialises the `const FEATURES` at the top level of the file, as in
   `("sse2", cfg!(target_feature = "sse2"))`. The table records the build, and its values only
   select what `cpu_flags` in a checkpoint's index lists. Any other platform condition in that file
   is reported, and so is a `cfg!` anywhere else there, such as in another array, an `if` or a
   call's argument.

## Enforcement

The tidy rule `target-cfg` (`xtask/src/tidy/tokens.rs`, `platform_conditions`), with its fixtures
and snapshot in `xtask/fixtures/tidy/`. Its registry row lists what it does not see.

## Consequences

- A platform branch in a tool is reviewed, not checked.
- `build_fields.rs` keeps its table where the output's other build fields are, instead of moving
  it into `kernels::math`.
- Known gaps, which the rule's detail names:
  - code in doc comments (#574);
  - a manifest's `[target.'cfg(..)']` tables and a build script's `CARGO_CFG_TARGET_*`
    variables;
  - branches at run time on `std::env::consts` or `is_*_feature_detected!`;
  - `#[target_feature(enable = ..)]`, and calls into `core::arch` or `std::arch`;
  - in `build_fields.rs`, a branch on a value that the table recorded. Today the only use of
    those values selects the names for `cpu_flags`; a later branch on one is reviewed, not
    checked.
  - a construct built to imitate the `FEATURES` table, which may pass because the rule matches
    tokens. Such a construct is evasion, which review covers (ADR-20261202-1638), not this rule.
    Ordinary Rust is no such construct: a const generic parameter named `FEATURES`, with
    attributes or without, is not taken for the table.

## Alternatives considered

- **ADR-0033's words over the whole tree.** The rule would fire on the tools' branches above,
  which they need. Each would then need an exception of its own, or a rewrite that removes a
  branch the tool relies on, for no gain in nami's results.
- **`kernels::math` alone within `crates/`, with no exception.** `build_fields.rs` would have to
  move its feature table into `kernels::math`, a module of math functions, away from the other
  build fields that the table belongs with.
- **`target_*` only.** `cfg(unix)` and `cfg_select!` would branch on the platform unchecked, by an
  ordinary change.

## Evidence

- On `main` at 70a3b3bd, `cfg(target_*)` or `cfg(unix)` appears in `apps/taskui/src/headless.rs`
  (10 times), `xtask/src/hook.rs`, `xtask/src/ratchet/` and `xtask/tests/`. Under `crates/`, it
  appears only in the 16 `cfg!(target_feature = ..)` entries of `build_fields.rs`.
- With this scope, `cargo xtask tidy` reports nothing on that tree.
