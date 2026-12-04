# ADR-20261204-1713: Mutants stop at first failure

- Date: 2026-12-04
- Deciders: maintainer
- Summary: Every cargo-mutants run on the root workspace passes nextest `--max-fail=1:immediate`
  to its test runs, through `.cargo/mutants.toml`. A mutant's test run stops at its first failing
  test. In `mutants (diff)` and `mutants (full)`, a mutant that makes one test fail and another
  hang therefore counts as caught, not as timed out. This loosens the timeout outcome of those two
  checks: the advisory `mutants (diff)` and the nightly `mutants (full)`. It can also loosen the
  required `ratchet`, in a rarer case: the hanging test starts 180 s or more into the run. What
  counts as missed does not change.

## Context

cargo-mutants counts a mutant as caught as soon as its test run fails. nextest's default
fail-fast starts no new test after the first failure, but waits for the tests already running.
Under a mutant, some of those tests are slow or hang. The #405 spike
(`docs/research/mutants-c-spike.md`) found that `--max-fail=1:immediate` sped up cargo-mutants'
run of 29 `ratchet/dialect/lints.rs` mutants 1.35x, with the same outcomes.

The flag also moves one outcome. `mutants (diff)` and `mutants (full)` give each mutant's test
run 120 s (`--minimum-test-timeout 120 --timeout-multiplier 0`). nextest kills a test at 120 s
after that test starts (`.config/nextest.toml`). Take a mutant that makes one test fail and
another hang. nextest waited for the hanging test, and cargo-mutants' limit, counted from the
start of the run, came first. So the mutant timed out, and a timed-out mutant fails the shard
(`mutants.yml`, `post-merge.yml`). With the flag, the run stops at the failure and the mutant
is caught. `mutants (diff)` is advisory (`continue-on-error`), and `mutants (full)` is the
nightly rotation. The required `ratchet` gives each run 300 s, and a timed-out mutant gets no
verdict there. nextest kills a hanging test before that limit when the test starts within 180 s
of the run's start, and then the mutant was caught already. The unmutated xtask suite took 41.7 s
alone on 4 CPUs, and 52.8 s per suite with two on 6 (ADR-20261203-1958). That ADR puts a runner
at about 1.5 times slower, but it compares the whole workspace on the runner with the xtask suite
alone locally. Those times are for the unmutated suite. A mutant that slows many tests can start
a hanging test after 180 s. Then the ratchet used to give no verdict, and with the flag it counts
the mutant as caught.

## Decision

1. **Every cargo-mutants run on the root workspace stops a mutant's test run at its first
   failing test.** `.cargo/mutants.toml` sets `additional_cargo_test_args =
   ["--max-fail=1:immediate"]` and `test_tool = "nextest"`. These runs are `mutants (diff)`,
   `mutants (full)` and the ratchet's xtask run. cargo-mutants 27.1.0 adds the test args only to
   test runs, so builds, and unviable mutants, are unchanged.
2. **A failing test catches the mutant, even if another test would hang.** In `mutants (diff)`
   and `mutants (full)`, such a mutant counts as caught, not timed out, so its shard no longer
   fails on it. In the required `ratchet`, the same holds when the hanging test starts 180 s or
   more into the run: the mutant counts as caught, where it gave no verdict. A mutant whose only
   effect is a hang is unchanged: it times out in `mutants (diff)` and `mutants (full)`, and in
   the ratchet nextest catches it when the hang starts within 180 s and it times out otherwise.
   If `mutants (diff)` becomes a required check, the code owner decides again whether this flag
   stays.
3. **The lints workspace and the ratchet's null mutant are unchanged.** `lints/` is its own
   workspace, with no `.cargo/mutants.toml`, and runs `cargo test`. The null mutant runs without
   the flag. It must pass every test, and the flag acts only after a failure. Its docs in
   `xtask/src/ratchet/mutants.rs` say that it runs the tests "as cargo-mutants runs them", which
   is inexact on that point (issue #429).

## Enforcement

`.cargo/mutants.toml` is a protected path (CODEOWNERS), so removing the flag or changing it needs
the code owner. That is the only enforcement: no check verifies that a run gets the flag. CI
keeps no mutant logs, so the evidence that the flag reaches each test command, and no build, is
the local measurement under Evidence.

## Consequences

- A mutant's test run ends at its first failure instead of waiting for the tests still running.
  That saves the most where slow tests run beside the one that fails.
- A hang that follows a failing test is no longer reported. The mutant is caught by the failing
  test either way. Only the extra report of the hang is lost, and that report came from a race
  between two limits, not from a rule.
- Every call site on the root workspace still passes `--test-tool nextest` itself. Setting
  `test_tool` in the config keeps a plain local `cargo mutants` from passing the flag to
  `cargo test`, which rejects it.

## Alternatives considered

- **Keep nextest's default fail-fast.** It is slower, and the timeouts it adds are an artefact
  of when the hanging test started, not a property of the mutant.
- **Pass `--cargo-test-arg=--max-fail=1:immediate` at each call site.** That is three places,
  two of them workflows and one ratchet code, so they could drift. The config is read by all
  three.

## Evidence

The measurements were made on 2026-12-04, with CI's flags (`--test-tool nextest
--cargo-arg=--locked --minimum-test-timeout 120 --timeout-multiplier 0 --no-shuffle -j 1`). Before
and after ran side by side under the same load, on a 32-thread host with a 1-minute load of 65 to
131 at the runs' starts and ends. "Before" read `main`'s config through `--config`. The caught,
missed, timeout and unviable lists are identical in each pair.

| Shard | Mutants | Test time before → after | Wall before → after |
|---|---|---|---|
| `xtask/src/ratchet/hunks.rs` | 38 (36 caught, 2 unviable) | 330 s → 244 s | 1905 s → 1836 s |
| `xtask/src/tidy/lints.rs`, shard 1/2 | 23 (21 caught, 2 unviable) | 306 s → 150 s | 1508 s → 1371 s |

The logs show `--max-fail=1:immediate` on every test command and on no `--no-run` build. Every
caught mutant's test run exited 100 (`TEST_RUN_FAILED`), which cargo-mutants accepts without a
warning. Neither shard had a missed or timed-out mutant.
