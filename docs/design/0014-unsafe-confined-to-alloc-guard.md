# ADR-0014: Unsafe code confined to the allocation guard

- Date: 2026-11-25
- Deciders: maintainer
- Amends: ADR-0004 (enforcement of "no unchecked hints")
- Summary: `unsafe_code` is `deny`, not `forbid`; `unsafe` exists only in `crates/alloc-guard`, under the repository's only `#[expect(unsafe_code)]`.
- Changed: 2026-12-23, #1197, ruled by the maintainer: the Summary, point 3 and Enforcement, the
  `#[expect]` is the only one for `unsafe_code`, not the only one, and the budget is not 1;
  Consequences, the guard crate's source has no code owner
- Changed: 2026-12-25, #1310, ruled by the maintainer: Enforcement, a row of the expect
  budget rises with the code owner's approval (ADR-0033, point 7)

## Context

ADR-0003 requires a counting global allocator in tests to prove that nothing allocates after init. Implementing a global allocator means writing `unsafe impl GlobalAlloc`.

ADR-0004 relied on `unsafe_code = "forbid"` to exclude `assert_unchecked`, `unreachable_unchecked` and `get_unchecked`. A `forbid` cannot be overridden locally, not even with `#[expect]`, so the allocator cannot be written under it. The published allocation-guard crates are unmaintained (`assert_no_alloc`, last released in 2021), and ADR-0001 rules out new dependencies anyway.

## Decision

1. The workspace lint changes from `unsafe_code = "forbid"` to **`unsafe_code = "deny"`**, and `undocumented_unsafe_blocks = "deny"` is added, so every `unsafe` block or impl needs a `// SAFETY:` comment explaining why it is sound.
2. `unsafe` is allowed in **exactly one crate**, `crates/alloc-guard`. It is a test-support crate that holds the counting allocator and nothing else. Its single `unsafe impl GlobalAlloc` carries one `#[expect(unsafe_code, reason = "...")]`.
3. That `#[expect]` is the only one for `unsafe_code` in the repository. It takes one place in the suppression budget (ADR-0006), which also counts the `#[expect]`s of other lints and the cargo-gamma directives (ADR-20261204-1926).
4. `alloc-guard` is only ever a dev-dependency. No runtime code links it.

## Enforcement

- **Clippy and rustc:** `unsafe_code = "deny"` and `undocumented_unsafe_blocks = "deny"` in `[workspace.lints]`.
- **Tidy rule `unsafe`:** rejects `unsafe` blocks, `unsafe fn`, `unsafe impl` and `unsafe trait` outside `crates/alloc-guard`, with a fixture test.
- **Tidy `expect-budget` and `expect-listed`:** `xtask/expect-budget.txt` holds the total of all suppressions and one row for each file and kind. Its only `unsafe_code` row allows one, in `crates/alloc-guard/src/lib.rs`. Only the code owner's approval can add or raise such a row (ADR-20261217-1032, point 3), and the file is code-owned.
- **Tidy runtime-dependency rule (ADR-0001):** keeps the crate out of `[dependencies]`.

## Consequences

- ADR-0003's no-allocation proof can be implemented in about 60 lines with no new dependency.
- The unchecked hints stay excluded. They need `unsafe`, which tidy now rejects outside the guard crate, so the guarantee moves from the compiler to tidy plus review of a single file, `crates/alloc-guard/src/lib.rs`. That file has no code owner (ADR-20261222-1353, point 1), so the reviewer app's review covers it.
- Counts are kept per thread, so tests that run in parallel threads do not disturb each other.

## Alternatives considered

- **Keep `forbid` and give the guard crate its own lint table.** Rejected. Cargo cannot override workspace lints per crate, so the table would have to be copied, and copies drift.
- **Depend on `assert_no_alloc` or a similar crate.** Rejected. It is unmaintained, and ADR-0001 rules it out.
- **Drop the allocation test and rely on `no_std` alone.** Rejected. `solver` is a std crate, and its time loop is exactly where an accidental allocation would happen.

## Evidence

- `#[expect]` cannot override `forbid`: this is rustc's documented semantics for `forbid`.
- Local check: `crates/alloc-guard/tests/counting.rs` shows that one `Vec::with_capacity` is counted exactly once and that an allocation inside `assert_no_allocations` fails the test.
