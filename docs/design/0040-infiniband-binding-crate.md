# ADR-0040: A binding crate for InfiniBand

- Date: 2026-11-26
- Deciders: maintainer
- Amends: ADR-0001 (a system library besides `libm`) and ADR-0014 points 2 to 4
  (`unsafe` in a second crate, a second `#[expect(unsafe_code)]`, and the first `unsafe` in
  runtime code)
- Summary: A crate `fabric` binds `libibverbs` behind the off-by-default feature `infiniband`,
  with `unsafe` confined to it. Amends 0001 and 0014 points 2 to 4 (a second crate with `unsafe`,
  a second `#[expect(unsafe_code)]`, the first `unsafe` in runtime code).
- Changed: 2026-12-23, #1123, ruled by the maintainer: Amends, the Summary and point 5 are not
  conditional, since the ADR is in force (ADR-20261129-1613, point 4)
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement, the `unsafe` allow-list has no
  code owner (ADR-0022), and the budget rises by one, whatever it is then
- Changed: 2026-12-23, #1197, ruled by the maintainer: Amends, the Summary and point 3, `fabric`'s
  `#[expect]` is the second for `unsafe_code`, not the second of all

## Context

Production runs use several nodes connected by InfiniBand (ADR-0034). From `std` alone, nami can
reach other nodes only over TCP, whose latency is roughly ten times that of RDMA. That figure is
background knowledge; measure it in M7. The fabric is reachable only through a C system
library. ADR-0034 accepted a small binding crate in principle. This ADR gives it a shape.

## Decision

1. **A crate `fabric`** binds `libibverbs`, the lowest-level and most stable interface for
   InfiniBand and RoCE. libfabric and UCX are not used: they are larger and add layers nami does
   not need.
2. **It holds only the binding.** It contains the `extern "C"` declarations for the verbs nami
   uses, and safe wrappers around them. It contains no communication logic, which stays in
   `Transport` (ADR-0039).
3. **`unsafe` is confined to this crate and `alloc-guard`.** This amends ADR-0014 in three
   places:
   - point 2: `unsafe` is allowed in two crates, `crates/alloc-guard` and `crates/fabric`;
   - point 3: `fabric` needs its own `#[expect(unsafe_code, reason = "...")]`, because the
     workspace sets `unsafe_code = "deny"`, so the repository then has two for
     `unsafe_code`, and the `#[expect]` budget rises by one;
   - point 4: unlike `alloc-guard`, `fabric` is runtime code. It is the first `unsafe` linked
     into a nami binary, and only into builds with the `infiniband` feature.

   Every `unsafe` block carries a `// SAFETY:` comment that names the invariant, and each
   wrapper asserts its preconditions before the call.
4. **The system library is linked only with the cargo feature `infiniband`,** which is off by
   default. Workstation builds, CI and every test run without it. No external crate is added, so
   the dependency closure of ADR-0001 stays `{libm}`.
5. **It is built in M7.** This ADR is in force before then, so that M7's plan can rely on it.

## Enforcement

- Tidy: the `unsafe` allow-list grows from `crates/alloc-guard` to also include `crates/fabric`,
  and `xtask/expect-budget.txt` rises by one, for `fabric`'s `#[expect(unsafe_code)]`, both in
  M7. The budget is a protected path. The allow-list, in `xtask/src/tidy/rust_source.rs`, is a
  rule path without a code owner (ADR-0022).
- Clippy: `undocumented_unsafe_blocks = "deny"` (ADR-0014) already requires the `// SAFETY:`
  comments. No tidy rule duplicates it (ADR-0006).
- The ADR-0001 dependency check is unchanged: no external crate.
- CI builds without the feature. A cluster job with the feature is planned with M7.

## Consequences

- RDMA latency and bandwidth become available without MPI.
- There is a second place with `unsafe` to review. It is small, but it is the first `unsafe` that
  runs in production, so its review carries more weight than `alloc-guard`'s.
- The InfiniBand path cannot be tested in CI. The in-process and TCP transports carry the logic
  tests, and the cluster carries the fabric tests.

## Alternatives considered

- **TCP only.** Rejected for production: latency at many nodes.
- **libfabric or UCX.** Rejected for now. They are larger, and nami needs only point-to-point RDMA
  and a few collectives. libfabric would be the choice if a cluster with Slingshot ever matters.
- **Binding MPI after all.** Rejected by ADR-0001 and ADR-0034.

## Evidence

- `libibverbs` (rdma-core) is the user-space verbs library on Linux InfiniBand systems.
- ADR-0014 (how `unsafe` is confined today).
- The maintainer's answers in the architecture discussion of 2026-11-26.
