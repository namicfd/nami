# ADR-20261205-1211: The stop hook fails where a Bazel build has no pinned bazelisk

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-20261204-1031 (point 6.1, "where the checkout has `MODULE.bazel` and bazelisk is
  installed" and "where Bazel is missing it runs `just check dylint` and says so when it
  blocks"; Consequences, "Bazelisk is pinned by sha256", "an untracked executable at
  `tools-local/bazelisk` or on `PATH` switches the gate to Bazel only when it is the pinned
  binary")
- Summary: In a checkout with a Bazel build (`MODULE.bazel`), the Claude Code stop hook runs
  `bazel/check.sh`, and fails, naming the pinned bazelisk and where to install it, when no
  bazelisk with the pinned sha256 is on `PATH` or in `tools-local/`; it never falls back to
  `just`. Only a checkout with no `MODULE.bazel` runs `just check dylint`.

## Context

ADR-20261204-1031 let the stop hook fall back to `just check dylint` where Bazel was missing,
and say so only when the gate blocked. Since #407 added Bazel, the task worktrees' sessions
had no pinned bazelisk on their `PATH`, so every one of their stop gates ran `just` without
Bazel's cache, and nobody noticed: a gate that passes prints nothing. The fallback hid the
fault it was there to soften.

The maintainer decided on 2026-12-05, relayed by their supervisor session, that the hook
fails hard there instead (ADR-20261204-1959: fail hard, one path, least machinery).

## Decision

1. **A checkout with a Bazel build runs only the Bazel gate.** Where the checkout has
   `MODULE.bazel`, the stop gate is `bazel/check.sh`. When neither the first bazelisk on
   `PATH` nor `tools-local/bazelisk` is an executable with the pinned sha256, the gate fails
   without running, and its message names what is missing and the fix: bazelisk v1.31.0,
   `bazelisk-linux-amd64`, the sha256 that `bazel/bazel.sh` pins, installed at
   `~/.cargo/bin/bazelisk` (which the session-start hook puts on `PATH`), and
   `bazel/README.md`. There is no fallback to `just`.
2. **A failure counts like any failed gate:** it blocks the stop up to three times in a row,
   then lets the agent go and tells the human that the work is not done (ADR-0019).
3. **A checkout with no Bazel build** (no `MODULE.bazel`, such as a branch from before #407)
   runs `just check dylint`, as before.

## Enforcement

- `GateRun::choose` in `xtask/src/hook.rs`; its unit test
  `the_gate_runs_with_bazel_only_where_it_can` covers no build, no bazelisk, a bazelisk that is not executable, one with another sha256, and the pinned one on
  `PATH` and in `tools-local/`, and checks that the failure names the fix.
  `a_bazel_build_without_bazelisk_fails_the_stop` in `xtask/tests/checkout.rs` runs the hook
  in a scratch checkout with `MODULE.bazel` and no bazelisk on `PATH`: the stop is blocked
  with the fix in its message, and `just` never runs.

## Consequences

- A session without the pinned bazelisk cannot finish cleanly in a checkout with a Bazel
  build until someone installs it. In the sandbox an agent may not be able to, so after three
  blocked stops the hook lets it go and tells the human, who installs it.
- Every other platform than linux-amd64 has no pin yet, so there the stop gate in a checkout
  with a Bazel build always fails until a pin is added.

## Alternatives considered

- **Keep the fallback and make its note louder.** A note on a passing gate is still easy to
  miss, and two paths stay; the fallback is what hid the fault.
- **Drop the hook's own check and let `bazel/bazel.sh` refuse.** The script already fails
  without the pinned bazelisk, but only after the gate starts, and its message does not say
  where the session looks for tools; the hook's check is already there and fails before any
  Bazel work.

## Evidence

Since #407 (7d02249) the task worktrees' stop gates ran `just` for want of a bazelisk on
their `PATH`, as found by the maintainer's supervisor session on 2026-12-05.
