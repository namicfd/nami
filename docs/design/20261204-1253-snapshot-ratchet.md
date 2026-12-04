# ADR-20261204-1253: The ratchet's cases get committed snapshots; every random placement stays

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0022 (point 3, the tidy corpus and end to end; point 5, the judge's steps)
- Summary: Every tidy rule has a committed snapshot, `xtask/fixtures/tidy/<id>.snapshot`: its
  table rows and what tidy reports on its fixtures at fixed paths. `just check` and Bazel check
  it from cache, and `cargo xtask ratchet snapshot --update` writes it but refuses a loosening.
  Later stages batch the corpus's tree copies and add a snapshot step to the CI judge. Every
  random placement of ADR-0022 stays, so no safeguard loosens.

## Context

The ratchet (ADR-0022) checks that a rule change keeps every case the base writes down. It plants
each tidy fixture at its virtual path and at paths drawn from a seed of the head commit, and runs
the head's tidy there. It cannot be a cached Bazel test: every push draws new placements, so a
cached ratchet would have rerun on 44 of the last 50 merges (#406). So an agent learns that a
change altered what tidy reports on a case only from CI, or from a local ratchet run: 662 s with
mutation testing, of which the tidy corpus is 21 s on 8 threads.

The maintainer decided on 2026-12-04 (#406) to go ahead with a hybrid: committed snapshots that
Bazel can cache, a CI judge that diffs them as data, and a CI observer that keeps a spot check of
random placements. This ADR was to show how much of the random placements' evidence the spot
check keeps, and to name every point that loosens or could loosen a safeguard.

Measured on this branch (Evidence has the numbers): a run plants 346 cases, 66 at their own paths
and **280 at random paths**. It also runs `tidy --root` 250 times, once per firing planting, at
0.67 s each, while `tidy --file` takes about 5 ms. So almost all of the corpus's cost is the 346
copies of the tree and the 250 whole-tree runs, not the number of placements. Planting many cases
in one copy keeps every placement and drops most of the cost. That is why this ADR thins no
placement: the spot check is all of them.

## Decision

1. **Every tidy rule id has a committed snapshot,** `xtask/fixtures/tidy/<id>.snapshot`, a rule
   path. It holds, as plain data, one line per fact:
   - the id's rows in tidy's tables, with the fields that the rule-set check compares
     (ADR-0022, point 3): `rule <kind>`, and `ban <table> <scope> banned=.. allowed=..`;
   - for each of the id's two fixtures, each `(rule, line)` pair that tidy reports on it at its
     virtual path, or `-` when it reports nothing;
   - for a firing fixture, the same at a fixed path (`snapshot.<kind>`) in each of 10 class
     directories that tidy's walk reads: the `src` of each of the five crates, the `tests` of
     the two crates that have them, `lints/src`, `xtask/src` and `xtask/tests`; wherever tidy
     reports anything there. So the file also records which of these classes a rule applies
     in, which a narrowed scope changes;
   - `fires tree` or `passes tree` for a fixture whose check reads the tree (an ADR, the style
     guide, a crate's manifest: 12 of the 66). The snapshot leaves these to the ratchet, which
     judges them on a real tree.

   The checks run against a root that does not exist, so a snapshot depends only on the fixtures
   and the tidy that made it, never on the tree around them. The file is one per id so that two
   rule PRs share a snapshot file only when both change what one rule's cases report: a shared
   generated file is what ADR-20261201-1517 removed. A lint's UI cases already have theirs, the
   `.stderr` files, and the ratchet already requires the base's run to reproduce them.

2. **The check.** A unit test regenerates every snapshot with the tree's own tidy and compares it
   with the committed files byte for byte (`the_committed_snapshots_are_current`). `just check`
   runs it under cargo, and Bazel runs it in `//xtask:unit_test`, from cache when neither xtask
   nor its data changed. It takes 0.08 s. A stale snapshot fails with the file's name and the
   command that fixes it.

3. **The update refuses a loosening.** `cargo xtask ratchet snapshot --update` writes the fresh
   snapshots and removes those of ids that are gone. If the fresh ones loosen the committed ones,
   it writes nothing and prints each loosening, unless `--loosen` is given. A loosening is:
   - a table row that the rule-set check would find loosened (the same code,
     `ratchet::source::loosened_rows`);
   - a pair that a firing case no longer reports at a path;
   - a passing case that reports anything other than before at its path (a pair more, which is
     today's corpus finding, or a pair less, which loosens another rule);
   - a case left to the ratchet that is gone, or a snapshot file that is gone.

   What only adds is no loosening: new ids, rows, paths and pairs on a firing case. `--loosen`
   only lets the files say what the code does: a deliberate loosening still needs an ADR and the
   admin bypass (ADR-0022, point 8), and the ratchet in CI still fails it.

4. **Every random placement stays.** The ratchet draws the placements of ADR-0022, point 3,
   unchanged at every stage of this ADR: for each case, a file of the tree overwritten and a new
   file in the case's own scope, and for a firing case a new file in every scope class of the
   head tree; all drawn from the seed of the base corpus and the head commit, with the header
   disguised. Per head that is about 280 random placements (111 in-scope, 169 by class), each
   judged as today, plus end to end at every firing planting. The spot check that #406 named is
   all of them. Thinning them would be a loosening and is not decided here (Alternatives
   considered gives the numbers).

5. **Stage 2: the corpus plants many cases in one copy.** `observe` plants the corpus's plantings
   in as few copies of the head tree as it can, never two at one path, runs `tidy --file` on each
   planting and `tidy --root` once per copy, and records which plantings each run covered. The
   judge judges each planting on the runs of its copy, with today's rules. Two guards keep a
   shared copy from crediting a planting with a pair it would not get alone:
   - a planting whose check reads the tree (point 1) gets a copy of its own, as today;
   - a firing planting that misses an expected pair in its copy, or a passing planting that
     reports a pair the base does not, is also run alone in a copy of its own, which `observe`
     decides with the base's code. The judge then judges that run, and requires it.

   So a shared copy can only turn a finding into a solo run, never into a pass. About 22
   whole-tree runs (14 copies and 8 plantings alone) replace 250.

6. **Stage 3: the CI judge reads the snapshots.** A new step of `ratchet::STEPS`, `Snapshot`,
   reads the base's snapshot files from its own checkout and the head's from the head as data,
   and records each loosening of point 3 as a finding. The observer runs the base's generator
   with the head's tidy as `tidy --file` on each fixture planted at each fixed path, and the
   judge requires its output to equal the head's committed files byte for byte; otherwise the
   head's snapshot is not what its tidy reports, which is a finding. The step adds to the checks
   of ADR-0022 and replaces none. The fault-injection test covers it as any step of `STEPS`.

7. **The class is unchanged.** A new snapshot file is a new file in a rule path, additive; a
   changed or removed one is an edit (ADR-0022, point 2). So an additive rule that also fires on
   another rule's firing case changes that case's snapshot and becomes an edit, which needs the
   reviewer app's approval. Treating a monotone snapshot diff as additive would narrow the edit
   class and needs its own decision.

8. **What loosens or could loosen a safeguard,** in plain words:
   - **Thinning the random placements:** not done (point 4).
   - **The shared copies of stage 2:** a planting is judged on a run over a tree that holds
     other planted cases. A case whose check reads the tree runs alone, and a miss is run alone,
     so the only way left for a shared copy to hide a loosening is head code whose report on one
     file depends on another file that the case's kind does not read. No honest rule does that,
     since a source rule is decided from one file (`RuleKind::Source`); it is the deliberate
     kind of ADR-0022, point 4, which the placements only harden against.
   - **`--loosen`:** a local switch. Until stage 3, CI does not read the snapshots and the
     ratchet judges the head's real output as before; from stage 3, the judge compares the
     head's snapshot with the base's and fails the loosening, whatever the files say.
   - **The snapshot is the head's own output, checked by the head's own test** until stage 3,
     like tidy's fixture tests. Nothing decides on it until then.
   - **Cases left out of the snapshot** (the 12 that read the tree, and every class the tree
     gains after the fixed list) are judged by the ratchet's placements as today. Nothing is
     lost.
   - **The fixed paths are public:** code could spare exactly `snapshot.<kind>` in the class
     directories. The random placements still meet it.

   None of these removes evidence that the ratchet gathers today. The maintainer's decision is
   whether to accept this ADR as written; thinning would be a separate one.

9. **Staging.** Stage 1 (points 1 to 3) lands with this ADR; the ratchet's behaviour in CI is
   unchanged by it. Stage 2 (point 5, #410) and stage 3 (point 6, #411) land each in a pull
   request of its own. Both change the ratchet's core, so the code owner reviews them.

## Enforcement

- Points 1 to 3: `xtask/src/ratchet/snapshot.rs`, run as `cargo xtask ratchet snapshot`. Tests:
  `the_committed_snapshots_are_current` (run by `just check`, by CI's `ci` workflow and by
  `bazel test //xtask:unit_test`), `cases_are_checked_at_fixed_paths`, `snapshots_round_trip`,
  `loosenings_are_found` and `an_update_refuses_a_loosening`.
- Point 4: the placements are `ratchet::plant` and `ratchet::corpus`, unchanged; the judge
  draws them again from the recorded seed and requires a run at each (ADR-0022, point 3).
- Points 5 and 6: their pull requests (#410, #411), with the fault-injection test of ADR-0022,
  point 3. Until they land, these points have no mechanism.
- Point 7: `ratchet::class`, unchanged.

## Consequences

- **An agent sees a changed tidy case in `just check`,** in 0.08 s, with the rule, the path and
  the line, instead of in a local ratchet run (21 s for the tidy corpus, 662 s with mutants) or
  in CI. Bazel caches the check with the unit tests.
- **Every rule PR updates a snapshot.** A new rule adds its file; a changed rule changes its own.
  A PR that forgets fails `just check` with the command to run.
- **CI time.** Stage 1 adds 0.08 s. Stage 2 cuts the tidy corpus's whole-tree runs from 250 to
  about 22: about 150 s of CPU a ratchet run, 21 s to about 3 s of wall time on 8 threads, and
  more on GitHub's 4-core runners. Stage 3 adds a few seconds (about 400 `tidy --file` runs at
  5 ms) and saves none: the CI ratchet stays uncached, because the placements still follow the
  head. The larger costs are elsewhere: mutation testing (640 s, #403 to #405) and CI tool setup
  (479 to 532 s, #401).
- **The snapshot shows more than the placements do.** It records where a rule does not fire on a
  firing case, and what a passing case reports for every rule, so a narrowed scope or another
  rule going silent on a passing case is a named loosening. Today's placements count only where
  the base reports what it reports at the case's own path.
- **Known gap:** until stage 3, the snapshots are checked only by the head's own test, and a PR
  can commit a loosened snapshot with `--loosen`; the ratchet's placements judge its real output
  as before.

## Alternatives considered

- **A spot check of `k` random placements per head instead of all 280** (#406's sketch). The
  fixed snapshot paths would keep the evidence about the current scope classes; what the random
  placements add beyond them is a special case of a path that the fixed paths miss (a file
  name, a directory, an existing file such as a `lib.rs`), a class the tree gains later, and
  code that recognises a planted case. A fixture has 2 random placements if it passes and up to
  12 if it fires. The chance that a uniform sample of `k` of the 280 meets a loosening that only
  `m` of them show:

  | `k` per head | `m` = 1 | `m` = 2 | `m` = 4 | `m` = 12 |
  |---|---|---|---|---|
  | 16 | 5.7 % | 11.1 % | 21.1 % | 51.4 % |
  | 32 | 11.4 % | 21.6 % | 38.6 % | 77.4 % |
  | 64 | 22.9 % | 40.6 % | 64.8 % | 95.9 % |
  | 128 | 45.7 % | 70.6 % | 91.5 % | 99.9 % |
  | 280 (this ADR) | 100 % | 100 % | 100 % | 100 % |

  A path special case on one passing case (`m` = 2) would go through 78 % of PRs at `k` = 32.
  With stage 2, all 280 cost about 2 s of `tidy --file` and a few copies, so thinning saves
  almost nothing. Rejected; the maintainer may still choose it, as a loosening of its own.
- **Fixed placements only, cached in CI.** The cheapest, and it drops the hardening of ADR-0022,
  point 4 entirely: a narrowing that spares any path but the fixed ones passes. Rejected.
- **bazel-lib's `write_source_files` with a `diff_test`** (#406's sketch). It needs a new Bazel
  module in `MODULE.bazel`, and its writer cannot refuse a loosening, which point 3 needs. A unit
  test of xtask's own code gives the same cached comparison, under cargo too.
- **One file for the whole snapshot, or one for the tables.** Every rule PR would change it, and
  rule PRs would invalidate each other's carried evidence in the merge queue, as
  `docs/RULES.md` did (ADR-20261201-1517). One file per id instead.

## Evidence

- **Placements**, counted on this branch's tree (6e92148 with #407's head) for seeds 0 to 9 with
  `corpus::plan`: 346 plantings a run, 66 at a virtual path, 279 or 280 random: 110 or 111 in the
  case's scope (an existing file and a new file, where the base reports the same) and 169 in the
  scope classes; 249 or 250 firing plantings, which end to end runs whole-tree; random
  placements per case from 0 to 12. The firing plantings share no more than 14 at one path, and 8
  of them read the tree.
- **Times**, on the maintainer's machine: `tidy --root` 0.67 s, `tidy --file` 5 ms (20 runs in
  0.10 s), `cargo xtask ratchet snapshot` 0.08 s (debug build). From #406: a local ratchet run on
  a rule-path edit 662 s, mutants 640 s, the tidy corpus 21 s wall and 155 s summed; CI's
  `ratchet (head)` 586 to 726 s, of which 479 to 532 s tool setup.
- **The snapshot**: 49 files, 605 data lines: 231 cells (27 firing and 27 passing cases at their
  own paths, 177 class cells) and 12 cases left to the ratchet.
- **Probabilities**: one minus `C(280 - m, k) / C(280, k)`, sampling without replacement.
- **Prior art**: committed baselines (Metalava API files, `buf breaking`, rustc's `.stderr` UI
  files) and git-ref ratchets (Spotless `ratchetFrom`), from #406's research comment.
