# ADR-20261211-1421: What keeps `alloc` and `std` out of the kernels

- Date: 2026-12-11
- Deciders: maintainer
- Amends: ADR-0003 (point 1, Enforcement, and the alternative "Clippy `disallowed_types`
  only"), ADR-0013 (point 4, the compiler's item, and the alternative "Keep the `Vec` bans
  with per-crate `clippy.toml` files"), ADR-0001 (Context, the compiler's ruling out of heap
  allocation)
- Summary: The compiler does not reject `extern crate alloc` in `kernels`: tidy's
  `alloc-free-crate` ban keeps `alloc` out of `kernels` and `base`, and tidy's
  `extern-crate-std` rule and CI's bare-metal build keep `std` out. The rules are unchanged.

## Context

Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR. Three ADRs credit
the compiler with a check that it does not make (#826):

- **ADR-0003**, point 1, says `kernels` is `#![no_std]` with no `extern crate alloc`, and "the
  compiler therefore rejects `Vec`, `Box` and `String` in that crate". Its Enforcement says
  "`kernels` has `#![no_std]` and no `alloc`, enforced by the compiler", and its alternative
  "Clippy `disallowed_types` only" lost because "bans by name are easy to get around; `no_std`
  without `alloc` cannot be". But nothing in the compiler stops the crate from declaring
  `extern crate alloc;`, which builds on the host and for `x86_64-unknown-none` (#564), and
  then `alloc::vec::Vec` allocates. Pull request #825 added tidy's `alloc-free-crate` ban,
  which rejects `extern crate alloc` and `alloc::` paths in `kernels` and `base`. On the host
  the compiler does not stop `extern crate std;` in a `no_std` crate either: tidy's
  `extern-crate-std` rule rejects it there, and CI's `bare-metal` job builds `base` and
  `kernels` for `x86_64-unknown-none`, which has no `std`. Both crates are `no_std` outside
  their tests only (`#![cfg_attr(not(test), no_std)]`).
- **ADR-0013**, point 4, lists "the compiler: `kernels` and `base` are `no_std` without
  `alloc`" among what enforces no allocation after init, and amends ADR-0003's Enforcement
  with it. Its rejected alternative "Keep the `Vec` bans with per-crate `clippy.toml` files"
  says "the `no_std` crates already make the ban a compile error".
- **ADR-0001**'s Context says that in a `no_std` crate without `alloc` "the compiler itself
  rules out heap allocation there", and that a std crate would "lose the compile-time
  no-allocation guarantee".

## Decision

1. **ADR-0003, point 1.** Read "The compiler therefore rejects `Vec`, `Box` and `String` in
   that crate" as "Without `std` or `alloc`, `Vec`, `Box` and `String` do not exist in that
   crate. The compiler does not reject `extern crate alloc;` there, so tidy's
   `alloc-free-crate` ban rejects `extern crate alloc` and `alloc::` paths in it". The rest of
   point 1 stands.
2. **ADR-0003, Enforcement, first item.** Read "`kernels` has `#![no_std]` and no `alloc`,
   enforced by the compiler" as "`kernels` is `no_std` outside its tests and has no `alloc`.
   Tidy's `alloc-free-crate` ban rejects `extern crate alloc` and `alloc::` paths in `kernels`
   and `base`; tidy's `extern-crate-std` rule rejects `extern crate std` there; and CI's
   `bare-metal` job (`just bare-metal`) builds both crates for `x86_64-unknown-none`, which
   has no `std`".
3. **ADR-0003, Alternatives considered, "Clippy `disallowed_types` only, with kernels in a std
   crate".** Read "Bans by name are easy to get around; `no_std` without `alloc` cannot be" as
   "Bans by name are easy to get around. `no_std` takes `std`'s allocating types out of the
   crate's scope, and leaves open two ways to allocate, both of which the crate must write
   out: `alloc`, by `extern crate alloc` or an `alloc::` path, which the `alloc-free-crate` ban
   covers, and `extern crate std`, which the `extern-crate-std` rule and CI's `bare-metal` job
   cover".
4. **ADR-0013, point 4.** Read the item "the compiler: `kernels` and `base` are `no_std`
   without `alloc`" as "`kernels` and `base` are `no_std` without `alloc`, as ADR-0003's
   Enforcement reads under point 2 above". The rest of point 4 stands.
5. **ADR-0013, Alternatives considered, "Keep the `Vec` bans with per-crate `clippy.toml`
   files".** Read "The `no_std` crates already make the ban a compile error" as "Outside
   their tests, in the `no_std` crates, `Vec` does not exist unless the crate declares `extern crate alloc` or
   `extern crate std`, which tidy's `alloc-free-crate` ban and `extern-crate-std` rule reject,
   so the crates already have the ban". The rest of the alternative stands.
6. **ADR-0001, Context.** Read "so the compiler itself rules out heap allocation there" as "so
   heap allocation there needs `extern crate alloc` or `extern crate std`, which tidy's
   `alloc-free-crate` ban and `extern-crate-std` rule reject", and "the compile-time
   no-allocation guarantee" as "that no-allocation guarantee".

## Enforcement

The `alloc-free-crate` row of `PATH_BANS` and the `extern-crate-std` rule in
`xtask/src/tidy/registry.rs`, which `just check` and CI run, and CI's `bare-metal` job in
`.github/workflows/ci.yml`. The known limits of `alloc-free-crate` are written beside its row.

## Consequences

- No rule changes: this records what the code and pull request #825 already do, which only
  tightened the checks.
- The same pull request corrects the same claim outside the ADRs: `TIGER_STYLE.md`'s Memory
  rule, which said allocation in `kernels` is a compile error, now says what is rejected and
  carries the tags of the two tidy checks beside `[compiler]`.

## Alternatives considered

- **Leave the ADRs as they are.** They would credit the compiler with a check that tidy does.
- **One ADR per amended ADR.** Each would correct the same claim, with the same approval.

## Evidence

- Issue #564: `extern crate alloc;` builds in `kernels`, on the host and for
  `x86_64-unknown-none`. Pull request #825 added `alloc-free-crate`. Issue #826.
