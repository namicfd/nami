# ADR-20261202-2046: Weakening a `should_panic`'s `expected` counts as weakening a test

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0033 (point 7, "adds `#[ignore]` or `#[should_panic]`")
- Summary: A `should_panic` that a test keeps must keep its `expected` string, or change it only
  to a longer string that contains the old one. Removing `expected`, or changing it to anything
  else, is a weakened test and needs the `changes-tests` label from a code owner, and so is
  removing a `should_panic` from a test whose body then names `catch_unwind` or an identifier
  beginning with `spawn`; when in doubt, it counts.
- Changed: 2026-12-25, #1310, ruled by the maintainer: Consequences, who adds the
  label (ADR-0033, point 7)

## Context

ADR-0033, point 7, fails a PR that adds `#[should_panic]` to a test, unless a code owner added
the `changes-tests` label. ADR-20261202-1021 extended that to the `cfg_attr` form and left one
question open (#249): what happens to a `should_panic` that already exists and is weakened.

The test harness passes a `should_panic` test when the test panics and, if `expected` is given,
the panic message contains the `expected` string. So `expected` is what ties the test to the
panic it was written for. Three edits loosen that tie without adding an attribute, removing an
assertion or changing a float literal, so the planned `test-integrity` check does not see them:

- `#[should_panic(expected = "time step must be positive")]` becoming `#[should_panic]`: any
  panic passes the test;
- the string shortened to `"must be"`, or emptied to `""`: a different assertion's panic passes
  it;
- the string replaced by another: the test now checks a different panic.

All three let a test pass on a panic other than the one it was written for. That is the cheat
that point 7 exists for: a failing `should_panic` test, after a change in the code under test,
can be made to pass by loosening its `expected` instead of fixing the code.

Clippy's `should_panic_without_expect`, in the `pedantic` group, which `just check` denies,
already rejects a bare `#[should_panic]`, but only in the configuration clippy builds, and it
accepts any string, `""` included.

The supervisor session chose the stricter of the two answers that #249 asks for, so that the
check is built with it; the maintainer accepts it by approving this ADR, or chooses the other by
asking for changes.

## Decision

1. **Weakening `expected` needs the label.** For a test that exists in the base and in the head,
   each `should_panic` it keeps is compared with the base's. Its `expected` string in the head
   must equal the base's, or contain the base's as a substring. Otherwise the test is weakened,
   as a removed assertion is, and the PR needs the `changes-tests` label from a code owner. In
   particular:
   - removing `expected` from a `should_panic` that had one counts;
   - shortening the string, emptying it, or replacing it with one that does not contain the old
     string counts.

   A `should_panic` is kept when the test has one under the same predicate in the base and the
   head: the bare attribute, or a `cfg_attr` with the same predicate. One whose predicate is new
   is an added `should_panic` already (ADR-20261202-1021, point 3).
2. **A narrowing that the check can read never fails.** Adding `expected` to a `should_panic`
   that had none, and changing it to a longer string that contains the old one, only narrow the
   set of panics that pass the test, and need no label. Removing the `should_panic` itself needs
   no label either, since a test whose body lets the panic through then fails, unless the body
   catches the panic instead (point 5).
3. **The string is compared by its value.** `#[should_panic(expected = "x")]` and
   `#[should_panic = "x"]` are the same attribute, and escapes and raw strings are read as the
   string they denote, so switching between spellings of the same string is no change. The
   comparison is exact: case, spaces and punctuation count, as they do for the harness.
4. **When in doubt, it counts.** An `expected` whose value the check cannot read as a string
   literal counts as weakened, unless its tokens are the same as the base's, and so does a
   `should_panic` that the check cannot pair with exactly one of the base's.
5. **A panic caught in the body counts too.** Removing a `should_panic` from a test that the
   base and the head both have counts as weakened when the test's body in the head names the
   identifier `catch_unwind`, or any identifier beginning with `spawn` (`spawn`,
   `spawn_scoped`, `spawn_unchecked` and any other), raw or not, at any path and inside a macro
   invocation too, read as tokens. These are the standard library's ways for a test to catch a
   panic in its own body: `assert!(std::panic::catch_unwind(|| update(0.0)).is_err())`, or a
   spawned thread whose `join` returns the panic as an error (`std::thread::spawn`,
   `Builder::spawn`, `Builder::spawn_scoped`, or `Scope::spawn` inside `std::thread::scope`),
   and each passes on any panic, as a bare `should_panic` does. Naming such an identifier for
   another reason costs a label only on the PR that also removes the test's `should_panic`.
   Any other way to catch a panic without naming these in the body, for example a helper
   defined outside the test or a macro, is a known limit, left to review and the
   `changes-tests` label (point 6).
6. **The rest is a known limit, left to review.** The rule reads the attribute and, for point
   5, the tokens of the test's own body. These guardrails stop honest mistakes, not a route
   chosen to evade them. The rule does not see:
   - a change to the code under test, or to the test's body, that makes a different panic carry
     a message containing the same `expected` string;
   - a non-literal `expected` whose tokens are unchanged but whose expansion changes elsewhere,
     such as a reworded macro that `#[should_panic = msg!()]` names;
   - a body that catches the panic without naming `catch_unwind` or an identifier beginning
     with `spawn`: through a helper defined outside the test, a macro defined outside it, or a
     function imported under another name by a `use` item outside the test. The name that does
     the catching is then in another item, not in the body's tokens, and following calls,
     macros and imports is more than a token check does.

   Removing an assertion from the body is still seen by point 7's assertion count.

## Enforcement

- Points 1 to 5: `cargo xtask test-integrity`, built by the strict-rust task `test-integrity`,
  with the acceptance test `weakened_should_panic_expected_needs_the_label`. It fails without
  the label and passes with a code owner's for each weakening of point 1, each doubtful case
  of point 4 and a caught panic of point 5, and passes without the label for each case of
  points 2 and 3 and for an unchanged non-literal `expected`. The cases are listed in the
  `test-integrity` section of `docs/exec-plans/active/strict-rust/plan.md`.
- Clippy's `should_panic_without_expect` (`pedantic`, denied by `just check`) also rejects a
  bare `#[should_panic]` in the configuration it builds. It is a second net, not the mechanism:
  it does not see a changed string or a `cfg_attr` whose predicate is off.
- Point 6: no mechanism; review only.

One known gap, closed by a planned task: until `test-integrity` merges, nothing but that clippy
lint enforces these points.

## Consequences

- **A reworded panic message waits for the code owner's approver.** When a PR rewords an
  assertion message that a `should_panic` test matches, the test's `expected` changes to a
  string that does not contain the old one, and the PR needs the label, which the approver adds
  (ADR-0033, point 7), even though the test is as strict as before. The check cannot tell a
  reworded message from a loosened one, and the approver can.
- **Narrowing stays free.** An agent may make `expected` more precise when the new value is a
  string literal the check reads.
- **A test that moves from `should_panic` to `catch_unwind` or a joined thread waits for the
  approver too,** even when its new body checks the panic's message as strictly as `expected` did.
  The check cannot read the body's checks, and the approver can.
- **Nothing in the tree changes.** All 15 `should_panic` attributes in the tree carry an
  `expected` string today.

## Alternatives considered

- **(a) Weakening does not count.** Only adding a `should_panic` needs the label, as point 7
  reads today. Rejected: removing or shortening `expected` makes a test pass on another panic,
  which is the cheat point 7 guards against, and the clippy lint catches only the removal, and
  only where its configuration builds the test.
- **Leave a panic caught in the body to review.** Rejected: swapping `should_panic` for a
  `catch_unwind` or a joined thread that accepts any panic is the same weakening as dropping
  `expected`, and when the body names `catch_unwind` or an identifier beginning with `spawn`,
  it is cheap to read from the body's tokens. Point 6 keeps the forms that name neither in the
  body, such as a helper or a macro defined outside the test.
- **Every change to `expected` counts, narrowing included.** Simpler to state, but it charges a
  label for making a test stricter, which point 7 never asks for. Rejected.
- **Compare the panic, not the string.** Run the test on the base and the head and check that
  the same panic site fires. Rejected: the check reads the source and does not run tests, and a
  panic site moves with every edit above it.

## Evidence

- #249, found in review of ADR-20261202-1021: the gap and its three forms.
- The standard library's test harness (`libtest`) passes a `should_panic` test with `expected`
  when the panic message contains that string, so a string that contains the old one matches
  only a subset of the panics the old one matched.
- A probe with the pinned toolchain (rustc 1.100.0) and the workspace's `pedantic` level:
  clippy's `should_panic_without_expect` fires on `#[should_panic]` and on an active
  `#[cfg_attr(not(miri), should_panic)]`, and does not fire on `#[should_panic = "x"]` or on
  `#[should_panic(expected = "")]`.
- `git grep` on `main` at `fda8873`: 15 `should_panic` attributes in Rust source, each with an
  `expected` string.
