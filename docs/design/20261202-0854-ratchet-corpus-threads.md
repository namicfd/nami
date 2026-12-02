# ADR-20261202-0854: Ratchet corpus threads

- Date: 2026-12-02
- Deciders: maintainer
- Summary: The ratchet's tidy corpus runs its plantings on up to 8 scoped threads, which take
  the next planting from a shared counter. Each planting runs in a fresh copy of the untouched
  head tree, so its runs depend only on the head and the planting. They are recorded in
  planting order.

## Context

`ratchet observe` (ADR-0022) plants every base tidy fixture in a scratch copy of the head tree
and runs the head's tidy on it. On a head that touches tooling, it ran 509 tidy runs, one after
another. 214 of them are `tidy --root` over the whole tree at about 0.8 s each. That made the
`ratchet (head)` job take about 6 minutes on every PR that touches tooling; the step itself took
329 s, and locally `observe` took 207 s on one core.

ADR-0033, point 5, bans `std::thread::spawn` and says that threads need an ADR of their own.
ADR-0039 is the ADR on the solver's threads: created at init, with blocks assigned statically,
without work stealing, so that the schedule is the same every run. The ratchet is a safeguard,
not the solver. What it must keep is that its observations, and so its verdict, never depend on
thread scheduling: every failure must be reproducible from the seed (ADR-0005).

## Decision

1. **The tidy corpus may run its plantings on threads,** at most 8 and at most what
   `std::thread::available_parallelism` reports. The threads are scoped (`std::thread::scope`,
   started with `std::thread::Builder::spawn_scoped`), so they borrow and never outlive the
   phase. `std::thread::spawn` stays banned (ADR-0033, point 5).
2. **A thread takes the next planting** from a shared `AtomicUsize`. This is the dynamic
   assignment that ADR-0039 excludes for the solver. It is allowed here because of point 3: no
   outcome depends on which thread ran it, so the schedule needs no fixing.
3. **Every planting runs in a fresh copy** of the head's scratch tree, made just before it in
   that thread's own directory. No planting writes to the scratch tree itself. So the runs of a
   planting depend only on the head and the planting: not on the thread, nor on what earlier
   runs left in a tree. `lint::observe`, which plants in the scratch tree afterwards, finds it
   as it was copied.
4. **Outcomes are recorded in planting order,** each at its planting's index, whichever thread
   ran it.
5. **A thread that cannot be started is not recorded.** The calling thread always runs, and the
   threads that did start take its plantings, with the same outcomes.

This ADR covers only the tidy corpus of `ratchet observe`. Threads anywhere else still need an
ADR of their own.

## Enforcement

- `ratchet::corpus::tests::plantings_on_threads_come_back_the_same_in_their_order` runs 24
  plantings on one thread and on four. Its stand-in for the head's xtask leaves a stray file in
  every tree it runs in. The test checks that the outcomes on one thread and on four are equal,
  that each run's tree held exactly its own planting and no earlier run's stray file, and that
  the scratch tree is unchanged.
- `ratchet::corpus::tests::a_planting_that_cannot_be_planted_fails_alone` checks that a
  planting that cannot be planted is an error at its own index, and that the others still run.
- The ban on `std::thread::spawn` (ADR-0033, point 5) is unchanged.
- Review: no check limits where scoped threads are started. A tidy rule that confined
  `spawn_scoped` and `thread::scope` to this file and to the solver would be the next rung.

## Consequences

- `observe` takes 76 s instead of 207 s on 4 cores, and 39 s on 8, on the same probe head. A
  GitHub runner has 4 cores.
- The xtask tests that run `observe` get faster too, and with them the gate's `just test`.
- Three behaviours change for a head whose tidy writes into its tree or deletes the planted
  file. None of them can turn a failure into a pass:
  - a stray file that one run leaves is no longer seen by later plantings' runs. Before, every
    later run in the one shared tree saw it;
  - there is no restore step any more, so a restore failure is no longer recorded, and a head
    that deletes the planted file no longer trips `Planted::remove`'s assertion;
  - `lint::observe` gets the scratch tree as it was copied, not as the corpus left it.
- When the head's `tidy --file` fails, its stderr names the absolute path of the planted file,
  which now lies in `corpus-<n>` rather than `head-tree`. The judge quotes that text only in a
  no-verdict reason.
- A copy of the head tree is made for every planting: about 5 MB and 350 files today, which
  takes milliseconds. A much larger tree would make the copies matter.
- A thread that panics still makes `observe` panic, once the other threads have finished their
  plantings.

## Alternatives considered

- **Static assignment, as ADR-0039 does for the solver.** Rejected: with a shared tree per
  thread, a stray file would still reach a different set of later runs for each number of
  threads, which depends on the machine. Fresh copies make the assignment irrelevant, and
  taking the next planting balances the uneven run times (0.02 s for `--file`, 0.8 s for
  `--root`).
- **One tree per thread, restored after each planting** (the first version of this change).
  Rejected in review: a file that the head's tidy leaves behind and that restores cleanly stays
  for that thread's later plantings, and which plantings a thread takes depends on timing.
- **Compare the tree with its pristine copy after each planting, and fail on a difference.**
  Rejected: a head whose tidy writes a file would then fail the ratchet, which is a new rule.
- **Keep the sequential loop.** Rejected: it is most of the 6 minutes that `ratchet (head)`
  takes on every tooling PR.

## Evidence

- `guardrails` runs of #226 and #227: `ratchet (head)` 367 s, of which `The base's ratchet
  observes the PR's tools` took 329 s.
- A probe head that changes only `xtask/src/queue.rs`: 509 runs (295 `--file`, 214 `--root`),
  `tidy --root` 0.79 s and `tidy --file` 0.02 s each. `observe` took 207 s sequentially, 76 s
  on 4 cores and 39 s on 8 (`taskset`). The observations JSON is byte-identical in all three.
