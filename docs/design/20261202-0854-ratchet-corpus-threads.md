# ADR-20261202-0854: Ratchet corpus threads

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0039 (point 2: threads with a take-next assignment, for the tidy corpus of
  `ratchet observe` only)
- Summary: The ratchet's tidy corpus runs its plantings on up to 8 scoped threads, which take
  the next planting from a shared counter. Each planting runs in its own copy of the untouched
  head tree, at a path named by its index, so its runs depend only on the head and the
  planting. They are recorded in planting order.

## Context

`ratchet observe` (ADR-0022) plants every base tidy fixture in a scratch copy of the head tree
and runs the head's tidy on it. On a head that touches tooling, it ran 509 tidy runs, one after
another. 214 of them are `tidy --root` over the whole tree at about 0.8 s each. That made the
`ratchet (head)` job take about 6 minutes on every PR that touches tooling; the step itself took
329 s, and locally `observe` took 207 s on one core.

ADR-0033, point 5, bans `std::thread::spawn` and says that threads need an ADR of their own.
ADR-0039, point 2, says "This is the ADR on threads that ADR-0033 point 5 asks for". It decides
threads created at init by `std::thread::scope`, with blocks "assigned statically, in contiguous
Morton ranges, without work stealing", and its Alternatives reject work stealing because "it
makes the schedule depend on timing". Its subject is the solver's blocks, but its point 2 is
the only decision on threads, so threads in the ratchet amend it.

The property that the static assignment protects is that results never depend on the schedule.
The ratchet needs the same property for a different reason: its observations, and so its
verdict, must be reproducible from the seed (ADR-0005).

## Decision

1. **The tidy corpus of `ratchet observe` may run its plantings on threads,** at most 8 and at
   most what `std::thread::available_parallelism` reports. The threads are scoped
   (`std::thread::scope`, started with `std::thread::Builder::spawn_scoped`), so they borrow
   and never outlive the phase. `std::thread::spawn` stays banned (ADR-0033, point 5).
2. **A thread takes the next planting** from a shared `AtomicUsize`. This amends ADR-0039
   point 2 for this phase only: the assignment depends on timing, but by point 3 no outcome
   does, so it needs no fixing. Taking the next planting balances the uneven run times
   (0.02 s for `--file`, 0.8 s for `--root`).
3. **Every planting runs in its own copy** of the head's scratch tree, at a path named by the
   planting's index, made just before it and removed after it. No planting writes to the
   scratch tree itself. So the runs of a planting, the paths they print included, depend only
   on the head and the planting: not on the thread, nor on what other plantings' runs left in
   a tree. `lint::observe`, which plants in the scratch tree afterwards, finds it as it was
   copied.
4. **The restore check stays.** After its runs, a planting is taken out of its copy as before
   (`Planted::remove`), and a copy that cannot be put back or removed is recorded as a failure
   of the phase, with the planting's runs.
5. **Outcomes are recorded in planting order,** each at its planting's index, whichever thread
   ran it.
6. **A thread that cannot be started is not recorded.** The calling thread always runs, and the
   threads that did start take its plantings, with the same outcomes.

Threads anywhere else still need an ADR of their own, and ADR-0039 point 2 holds for the
solver as written.

## Enforcement

- `ratchet::corpus::tests::plantings_on_threads_come_back_the_same_in_their_order` runs 24
  plantings on one thread and on four, in the same work directory. Its stand-in for the head's
  xtask prints what its tree holds and the path it was given, and leaves a stray file in every
  tree. The test checks that the two outcome lists are equal byte for byte, that each run's
  tree held exactly its own planting and no other planting's stray file, that each file run is
  given its planted file, that no copy is left, and that the scratch tree is unchanged.
- `ratchet::corpus::tests::a_tree_that_cannot_be_restored_is_a_failure` checks point 4: a
  head's tidy that writes into a directory its planting created makes that planting a failure
  of the phase, with its runs kept, that the next planting still runs, and that no copy is left.
- `ratchet::corpus::tests::a_planting_that_cannot_be_planted_fails_alone` checks that a
  planting that cannot be planted is a failure at its own index, with a reason that names its
  fixture, and that no copy is left.
- The ban on `std::thread::spawn` (ADR-0033, point 5) is unchanged.
- Review: no check limits where scoped threads are started. A tidy rule that confined
  `spawn_scoped` and `thread::scope` to this file and to the solver would be the next rung.

## Consequences

- `observe` takes 76 s instead of 207 s on 4 cores, and 39 s on 8, on the same probe head. A
  GitHub runner has 4 cores.
- The xtask tests that run `observe` get faster too, and with them the gate's `just test`.
- What changes, only for a head whose tidy writes into its tree:
  - a file that one planting's run leaves, and that the restore does not catch (a file outside
    the directories the planting created), is no longer seen by later plantings' runs. Before,
    every later run in the one shared tree saw it, and such a file could change what a later
    run printed. This is a loosening for that head: a later run that the stray file made fail
    or give no verdict now runs on a clean tree;
  - after a restore failure, the later plantings still run and are recorded. Before, recording
    stopped there. The restore failure itself is still a failure of the phase, so the verdict
    still fails;
  - `lint::observe` gets the scratch tree as it was copied, not as the corpus left it.
- A head whose tidy deletes its planted file still trips `Planted::remove`'s assertion and
  makes `observe` panic, now once the other threads have finished their plantings.
- Each planting copies the head tree: about 5 MB and 350 files today, which takes milliseconds.
  A much larger tree would make the copies matter.

## Alternatives considered

- **Static assignment, as ADR-0039 does for the solver.** Rejected: it is not needed once no
  outcome depends on the assignment, and with uneven run times it leaves threads idle.
- **One tree per thread, restored after each planting** (the first version of this change).
  Rejected: a file that the head's tidy leaves behind and that the restore does not catch stays
  for that thread's later plantings, and which plantings a thread takes depends on timing.
- **Fail a planting whose copy holds anything besides the head tree and its planted file.**
  Rejected: it would turn the loosening above into a new failure for every head whose tidy
  writes a file, which is a new rule for the code owner to decide separately.
- **Keep the sequential loop.** Rejected: it is most of the 6 minutes that `ratchet (head)`
  takes on every tooling PR.

## Evidence

- `guardrails` runs of #226 and #227: `ratchet (head)` 367 s, of which `The base's ratchet
  observes the PR's tools` took 329 s.
- A probe head that changes only `xtask/src/queue.rs`: 509 runs (295 `--file`, 214 `--root`),
  `tidy --root` 0.79 s and `tidy --file` 0.02 s each. `observe` took 207 s sequentially, 76 s
  on 4 cores and 39 s on 8 (`taskset`). The observations JSON is byte-identical in all three.
