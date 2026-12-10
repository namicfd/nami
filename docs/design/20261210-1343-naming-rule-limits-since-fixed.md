# ADR-20261210-1343: Naming-rule limits since fixed

- Date: 2026-12-10
- Deciders: maintainer
- Amends: ADR-20261204-1501 (point 4, the items on a type alias, on `lints/` and on a parameter
  that a trait declares as `_`, and the code owner's clause on the short names in `lints/`;
  Enforcement, the issues that track point 4)
- Summary: issues #442, #460, #461 and #462 are closed, so ADR-20261204-1501, point 4, keeps
  only the rest of the type-alias limit that #442 left, now tracked by #794, drops the
  `lints/` and `_` parameter limits, and its Enforcement no longer names them as tracking its
  fixes.

## Context

ADR-20261204-1501, point 4, lists known limits of the naming rules, accepted by the code
owner, each with its issue. Its Enforcement, as ADR-20261210-0117 reads it, says that "issues
#442, #770, #773, #774, #460, #461 and #462 track their fixes". Four of those issues are now
closed:

- **#442.** The item reads "`callbacks-last` does not see a callback behind a type alias,
  declared in the same file or in another". Pull request #769 fixed #442 for an alias that the
  file declares: `callbacks-last` reads a parameter's type through the file's type aliases,
  under the conditions listed in its row in `xtask/src/tidy/registry.rs`. That row keeps as
  known limits an alias declared in another file or imported from one, an alias that the rule
  does not read, and a callback passed as an alias's type argument. Issue #794 tracks them.
- **#460 and #462.** The item reads "in `lints/`, which the workspace's lint table does not
  cover, clippy's `renamed_function_params` does not run, and `abbreviation` spares the
  parameters of a trait implementation other than those of `From`, `FromStr`, `TryFrom` and
  `Visit`", and goes on: "nor does `min_ident_chars` run there". Pull request #755 fixed #460
  and #462: `lints/Cargo.toml`'s `[lints.clippy]` table turns on `min_ident_chars` and
  `renamed_function_params`, and `just clippy` and Bazel's `//lints:clippy` run clippy there.
  Pull request #787 removed the exemption of `From`, `FromStr`, `TryFrom` and `Visit`:
  `abbreviation` now reads every parameter of a trait's implementation, and spares only a
  name that a trait outside the tree dictates, listed in `DICTATED_PARAMETERS`
  (`xtask/src/tidy/tokens.rs`), where the file reaches that trait by its full path. The code
  owner's decision of 2026-12-05 that closes point 4 also names "the short names in `lints/`
  (#462)" as a known limit.
- **#461.** The item reads "a parameter that a trait declares as `_` or with a leading `_` is
  named by the implementation, which clippy's `renamed_function_params` allows, and
  `abbreviation` spares it as a trait-implementation parameter, so a forbidden abbreviation
  there is not reported". Pull request #787 fixed #461 with the same change: such a parameter
  is read.

So these items name gaps that the code no longer has, or no longer has in full. Since
ADR-20261129-1613, an ADR on `main` changes only through a new ADR.

## Decision

1. **ADR-20261204-1501, point 4, the item on a type alias.** Read it as: "`callbacks-last`
   does not see a callback behind a type alias declared in another file or imported from one,
   or behind an alias that it does not read (its row in `xtask/src/tidy/registry.rs` lists the
   aliases it reads), nor a callback passed as an alias's type argument, such as `Hold<fn()>`
   with `type Hold<T> = Box<T>;` (#794); the narrower rest of the limit of #442, accepted in
   comment 4804768775, 2026-12-04;".
2. **ADR-20261204-1501, point 4, the item on `lints/`.** Read point 4 without it: the item
   that begins "in `lints/`, which the workspace's lint table does not cover" and ends "(#462;
   the code owner's decision of 2026-12-05 below);" is no longer a known limit.
3. **ADR-20261204-1501, point 4, the item on a parameter that a trait declares as `_`.** Read
   point 4 without it: the item that begins "a parameter that a trait declares as `_` or with
   a leading `_`" and ends "it is waived only because no nami code hits it" is no longer a
   known limit.
4. **ADR-20261204-1501, point 4, the code owner's decision of 2026-12-05.** Its clause "and
   that the short names in `lints/` (#462), which nami code does use, are a known limit too"
   no longer waives anything, since `min_ident_chars` runs in `lints/`. The rest of that
   decision stands.
5. **ADR-20261204-1501, Enforcement, point 4.** Read "issues #442, #770, #773, #774, #460,
   #461 and #462 track their fixes", as ADR-20261210-0117 reads it, as "issues #770, #773,
   #774 and #794 track their fixes; #442, closed by pull request #769, left the rest of the
   type-alias limit recorded in that row, which #794 tracks".

The rest of point 4 and of its Enforcement stands.

## Enforcement

- The type-alias item: `Aliases` in `xtask/src/tidy/tokens.rs` holds the file's type aliases,
  through which `callbacks-last` reads a parameter's type, and the `callbacks_last_rule_reads_*`
  tests in that module pin it; the `callbacks-last` row of `xtask/src/tidy/registry.rs`
  records the rest, and issue #794 tracks it.
- The `lints/` item: the `[lints.clippy]` table of `lints/Cargo.toml`, which `just clippy` and
  `//lints:clippy` apply.
- The `_` parameter item, and the trait-implementation parameters in `lints/`: `Dictation` and
  `DICTATED_PARAMETERS` in `xtask/src/tidy/tokens.rs` decide which parameters of a trait's
  implementation `abbreviation` spares; every other one is read. The tests
  `abbreviation_reads_trait_parameters` and `dictation_reads_the_trait_s_full_path` and the
  fixture `abbreviation.fires.fixture` pin it.

## Consequences

- No rule changes: this records what pull requests #755, #769 and #787 already did, which
  only tightened the checks.

## Alternatives considered

- **Leave point 4 as it is.** It would list as accepted gaps ones that the code has closed.
- **One ADR per issue.** Each would amend the same point, with the same approval.

## Evidence

- Issue #442, closed by pull request #769, and issue #794, which tracks the rest.
- Issues #460 and #462, closed by pull request #755.
- Issue #461, closed by pull request #787.
