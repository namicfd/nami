# ADR-20261205-1700: Test integrity gates that cannot skip

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-20261202-1021 (point 4, and the strict-rust plan's list "Skips under a `cfg`
  predicate", entries "Tests and test code" and "Other predicates")
- Summary: For `cargo xtask test-integrity`, a `cfg_attr` that applies only attributes which
  neither remove an item nor skip a test (`no_std`, `allow`, `warn`, `deny`, `forbid`, `expect`,
  `doc`, `inline`, `cold`, `must_use`, `deprecated`, `repr`, each named by one identifier) is no
  gate. A module's predicate makes everything in it test code only when it
  names `test` outside every `not(..)`. Every other predicate still counts as before, `not(test)`
  included where it gates a test.
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement, who reviews a new harmless
  attribute (ADR-20261222-1353)

## Context

ADR-20261202-1021, point 4, counts any skip under a `cfg` predicate that test code gains as an
added ignore, and a test new in a PR gains the predicates of the modules that enclose it. The
plan's list applies it: the condition of every `cfg_attr` counts as a predicate, and every item
in a module whose predicate names `test` is test code. When in doubt, a change counts.

`crates/base` and `crates/kernels` both start with `#![cfg_attr(not(test), no_std)]`. Read by
the plan's list, its predicate `not(test)` encloses every test of both crates, and both crate
roots are test code. So every new test in either crate needs the `changes-tests` label, and so
does any lint attribute added under a predicate in test code. M0 adds tests to these crates in
most PRs, so each would wait for a code owner's label, for a predicate that skips nothing.

The local review of PR #502, which builds the check, found this by running the check: a second
test added to an unchanged `#[cfg(test)] mod tests` in a crate with that header failed, and the
same change without the header passed. That is the case the plan lists as one that passes.

## Decision

1. **A `cfg_attr` that applies only harmless attributes is no gate.** The harmless attributes are
   `no_std`, `allow`, `warn`, `deny`, `forbid`, `expect`, `doc`, `inline`, `cold`, `must_use`,
   `deprecated` and `repr`, each named by one identifier. `no_main` is not among them: with a
   hand-written entry point it could stop a crate's tests from running. None of them removes an
   item or keeps a test from running. Any other attribute counts, and so does an attribute named
   by a path, such as `tool::name`, since it may be a macro that removes the item. A `cfg_attr`
   that applies `cfg`, `cfg_attr`, `test`, `ignore` or `should_panic` counts as before.
2. **Test code by a module's predicate needs `test` outside every `not(..)`.** A module whose
   predicate names `test` only inside a `not(..)`, as in `#![cfg_attr(not(test), no_std)]`, is
   compiled without the tests, not for them, so it does not make its items test code. Its
   predicate still counts wherever it gates a test: `#[cfg(not(test))]` on a module that
   encloses a test is a gate on that test.
3. **Adding a name to the harmless attributes needs a policy ADR**, as any entry of the plan's
   list that counts less does (ADR-20261202-1021).

## Enforcement

`xtask/src/test_integrity/model.rs`: the constant `HARMLESS` and `applies_only_harmless` for
point 1, `requires_test` for point 2. The test
`xtask::test_integrity::tests::harmless_configuration_attributes_are_no_gate` pins point 1:
- a new test under the header passes, in the crate root and in a file below a `mod`;
- a gained `cfg_attr(.., allow(..))` passes;
- a `cfg_attr` that applies `cfg` still needs the label;
- a `cfg_attr` that applies an attribute named by a path still needs the label.

The same test pins point 2 on a module gated `#[cfg(not(test))]`, without the header:
- a gate gained in it, where no test stands, passes;
- a new test in it still needs the label.

The other acceptance tests of `test-integrity` still pass. Point 3: the reviewer app's
review of `xtask/src/test_integrity/`, which has no code owner (ADR-20261222-1353), and the code
owner's of the policy ADR.

## Consequences

- A new test in `crates/base` or `crates/kernels` needs no label of its own.
- A lint attribute under a predicate in test code needs no label.
- A harmless attribute that is a macro under one of these names would pass. The names are
  builtin attributes, and a proc macro cannot shadow a builtin attribute's name.
- `deny` or `forbid` under a predicate can make one configuration fail to build. That is a
  failed build, not a skipped test.

## Alternatives considered

- **Keep counting both, as the plan's list does.** Every new test in two of M0's crates would
  wait for a code owner's label, for a predicate that skips nothing. That is the cost the label
  is meant to spend only on real skips.
- **Ignore `not(test)` everywhere.** `#[cfg(not(test))]` on a module that encloses tests is a
  real skip: those tests never compile. Point 2 exempts the predicate only from making test
  code, never from counting as a gate.
- **Exempt only `no_std`.** That is narrower, but a lint level under a predicate in test code,
  such as `cfg_attr(feature = "x", allow(dead_code))`, would still need the label. Like
  `no_std`, it skips nothing.

## Evidence

The seventh local review of PR #502 reproduced the false positive with the head's binary: a new
test in an unchanged `#[cfg(test)] mod tests` under `#![cfg_attr(not(test), no_std)]` made the
check exit 1, and the same change without the header passed. `crates/base/src/lib.rs` and
`crates/kernels/src/lib.rs` both start with that header.
