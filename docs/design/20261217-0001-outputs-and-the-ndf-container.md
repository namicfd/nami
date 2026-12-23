# ADR-20261217-0001: Outputs and the ndf container

- Date: 2026-12-17
- Deciders: maintainer
- Summary: Everything a run writes is a named output of one kind: `checkpoint`, a reduction such
  as `cast`, or `scalars`. Each output time of a checkpoint or a reduction is a `.ndf` directory
  with a text index, the resolved configuration, a block table and data files, one per node: no
  ghost cells, the problem's definition included, unknown fields ignored unless `[requires]`
  names them.
- Changed: 2026-12-23, #1123, ruled by the maintainer: Amends is gone, since ADR-0041 now says it;
  the Context and point 6, the wording that goes with that
- Changed: 2026-12-23, #1134, ruled by the maintainer: point 1, ADR-20261222-2149 defines the
  interface of the outputs extension point
- Changed: 2026-12-23, #1168, ruled by the maintainer: the Summary and Consequences, only an
  output time of a checkpoint or a reduction is a directory
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement of points 3 and 5,
  `xtask/src/determinism.rs` is not protected (ADR-20261222-1353)

## Context

ADR-0041 first fixed nami's own output format for M0: one file per output time, a text header, then
each block's raw `f64` values with their ghost cells, at offsets computed in advance. Checkpoints
are the same files, and the per-step diagnostics go to `diagnostics.jsonl`. That served the 1D
walking skeleton. The maintainer's planning for a data viewer (2026-12-16 and 2026-12-17) found what
it lacks for the viewer, for 3D and MHD, and for runs on many nodes:

- **What a reader needs to know.** The header names no variable and gives no coordinates, and it
  does not say which problem the run solved, so a viewer cannot pick the exact solution to
  compare with.
- **Ghost cells.** The solver refills them from the interior at the start of every stage, and
  the output fills its own copy just before writing (`crates/solver/src/cli.rs`). Storing them
  costs (n + 2g)³/n³ of the data: 1.95× for blocks of 16³ with g = 2, 1.42× for 32³.
- **One kind of output.** Everything is a full `f64` state. A run cannot write a cheap, frequent
  output for analysis beside its checkpoints.
- **Many nodes.** All ranks write into one shared file. On Lustre, writers on different nodes
  then contend for the same stripe locks even when their bytes do not overlap.
- **Extensibility.** The reader refuses any `format_version` but its own, so every added field
  breaks every older tool.
- **Names.** `.nami` names the project, not the file. "Diagnostics" read as logs. Output numbers
  have at least five digits, so names sort wrongly past 99,999.

The research for that plan (the formats of Athena++, AthenaK, Parthenon, AMReX and Cholla; the
parallel I/O literature) is summarised under Evidence.

## Decision

1. **Outputs.** Everything a run writes is an *output*, named in the configuration as
   `[output.<name>]`, with a `kind` and an interval and no defaults. The name is lowercase
   letters, digits and `_`, and starts with a letter. A `checkpoint` or a reduction takes
   `time_interval`, as `output.time_interval` does today, and `scalars` takes `step_interval`,
   as `diagnostics.step_interval` does. The kinds:
   - `checkpoint`: the full state, in `f64`, from which a run restarts and which the viewer
     reads. A simple run may write only checkpoints.
   - reductions of the state, each cheaper and so written more often: `cast` (chosen variables
     cast to `f32` or `f64`) first, and later kinds such as slices and projections. A problem
     crate may add its own kinds, for example to store a derived field, through the outputs
     extension point of ADR-0035 and ADR-0037. ADR-20261222-2149 defines that point's
     interface. ADR-0037 leaves it to "the first plan that needs one", which is the `outputs`
     plan that follows this ADR.
   - `scalars`: global numbers every n steps (the time, the time step, the conservation totals
     and the activation counts of ADR-0041, point 4), one JSON line per record, with every
     float in the shortest form that reads back to the same bits. This replaces the diagnostics
     file.

   The run's directory moves to `run.directory`. A cast refuses a value outside the range of
   `f32` rather than writing an infinity (ADR-0005: NaN is a bug). A nonzero value of
   magnitude at most 2⁻¹⁵⁰, half of `f32`'s smallest subnormal, becomes zero, as a cast does:
   a Gaussian exp(−x²/w²) falls below it at x ≈ 10.2w, so refusing such values would stop
   sound runs. Below 2⁻¹²⁶, from x ≈ 9.35w, values keep only part of their precision. The
   viewer refuses a derivation from such values, or one that would divide by such a zero
   (ADR-20261217-0004, point 4).
2. **Layout.** Each output has its own directory, `<run>/<name>/`, and each output time a
   directory `NNNNNN.ndf/` in it. The number is that output's own counter, from 0, in exactly
   six digits, so 000000 to 999999: init refuses a run whose counter would pass 999999, that
   is, a run that would write one output more than a million times, and names the interval to
   raise. A `scalars` output is the file `<run>/<name>.jsonl`.
3. **The container.** A `.ndf` directory holds a text index, the resolved configuration as a
   file that `run` reads again as it is, a binary table with one record per block, and one or
   more data files. Each block's values are stored at an offset that the table gives and that
   is known before anything is written, as before (ADR-0041, point 5).
   The data are interior values only, with no ghost cells, each variable in its own shape: a
   face-centred field has n + 1 faces along its axis. Byte order is little-endian. The layout
   in detail is a technical decision (`docs/decisions/`).
4. **One data file per node.** By default an output time has one data file per node, written by
   one writer that gathers its node's blocks; a setting, which comes with M7, lowers the count,
   and 1 gives a single file. Until the communication layer (ADR-0039, M7), there is one node
   and one file.
5. **What every `.ndf` output records,** in its index unless this says otherwise:
   - the format's name and version;
   - the output's name and kind, and the parameters of its reduction;
   - the time and the steps;
   - the version metadata of ADR-0041, point 6;
   - the resolved configuration, in its own file (point 3);
   - **the problem's definition:** the name that the problem crate declares, the equation
     system and its parameters, the boundary conditions, and the problem's own configuration
     keys. Every constant that shapes the solution, such as the bounds of the advection
     problem's pulse, is such a key, so that a reader can rebuild the exact solution;
   - the mesh: the domain's bounds, the coordinate system, the block size, the levels;
   - each variable: its name, centring, vector component and type.
6. **Versions and unknown content.** The version is a major and a minor number.
   - A reader refuses another major version and reads any minor one. A minor version only adds
     content that older readers may ignore.
   - Readers ignore unknown keys and sections of the index, except `[requires]`. That section
     names the features a reader must understand to read the data correctly, such as refinement
     levels or a compression. A reader refuses a feature it does not know, and its message names
     it.
   - The index states the size of a block table's record. New fields go at the end of the
     record, and readers skip the bytes they do not know.

   The configuration stays strict (ADR-0041, point 3): it is a person's input, so an unknown key
   is a typo. A data file may come from a newer build, so an unknown field is normal.
7. **Writing is complete or invisible.** A writer writes into `NNNNNN.ndf.partial/` and renames
   it to `NNNNNN.ndf/` once every file is written. Readers list only names that end in `.ndf`.
   - `rename` replaces only an empty directory. So when `NNNNNN.ndf/` exists, as after a
     restart from an earlier checkpoint, the writer first renames it to `NNNNNN.ndf.old/`,
     then renames the new one into place, then removes the old one. For that moment the number
     is missing, never incomplete.
   - The next write of a number removes a `.partial` or `.old` directory that a crash left.
8. **Restart from any decomposition.** A checkpoint stores its blocks by Morton key and records
   nothing about which thread or rank wrote them. A restart may use any number of threads and
   ranks, with the same block size. Its bits are those of the uninterrupted run (ADR-0039,
   point 5; ADR-0041, point 8). A restart refuses a checkpoint of another major version, and
   otherwise compares builds as ADR-0041, point 7, says. Of the `scalars` file it keeps the
   records that it keeps of the diagnostics file today (`diagnostics_kept` in
   `crates/solver/src/restart.rs`): those of the steps before the checkpoint's, and that
   step's own when it falls on the interval. Then it appends its own.

## Enforcement

The checks below are planned with the tasks of the `outputs` plan, which follows this ADR.

- Point 1: configuration tests that each output names its kind and its interval, and that an
  unknown kind, the other kind's interval and a name outside the rule are each refused with
  the allowed ones; a test that a cast of a value beyond `f32`'s range fails.
- Point 2: a test that init accepts a run whose last number is 999999 and refuses one whose
  counter would pass it.
- Points 3 and 5: round-trip tests of the writer and reader; the determinism hashes of
  `crates/solver/determinism.txt` do not change: they cover interior cells only, and the bytes
  of the diagnostics file, which the `scalars` file keeps line for line.
  `cargo xtask determinism` reads the outputs it hashes, so its reader
  (`xtask/src/determinism.rs`) moves to the container, and to the `scalars` file, in
  the same change as the solver's writer. Old and new never run side by side
  (ADR-20261205-0442). The output that `ndf` commits for the numpy reader
  (ADR-20261217-0003) is a stored test expectation, so the task that adds it adds a line for
  `crates/ndf/tests/fixtures/` to `.github/CODEOWNERS`, as ADR-20261217-0002, point 5, does
  for apps.
- Point 6: reader tests that an unknown key and an unknown section still read, and that an
  unknown `[requires]` feature, another major version and a truncated file are each refused,
  with a message that gives the fix.
- Point 7: tests that a reader lists no `.partial` or `.old` directory, and that a write over an
  existing number, and over a `.partial` or `.old` one, leaves only the new output.
- Point 8: the existing bitwise restart test (`crates/solver/tests/restart.rs`) runs on the new
  container, and a restart into the run's own directory over later outputs leaves the
  uninterrupted run's outputs and `scalars` file. The test that restarts from 2 ranks onto 3
  comes with M7 (point 4).
- Review: a new kind, key or section says in the technical ADR or the code where it is read. A
  change to the index, the block table or a record's layout states its class, a minor version,
  a `[requires]` feature or a major version, and why. No check can tell which a change needs.

## Consequences

- A viewer, a numpy reader or a remote server can read any output from its index alone,
  choose the right exact solution from the problem's definition, and read only the blocks it
  needs.
- Checkpoints shrink by the ghost cells: by a factor of 1.42 to 1.95 in 3D with small blocks.
- Every configuration changes: `output.directory`, `output.time_interval` and
  `diagnostics.step_interval` give way to `run.directory` and `[output.<name>]` tables, and a
  problem's constants that shape the solution become keys that every configuration spells out.
- An output time of a checkpoint or a reduction is a directory, not a file. Copying one means
  copying a directory.
- At 128 nodes, 1,000 output times write 128,000 data files. Clusters with file quotas lower
  the data files per output (point 4).
- New fields no longer break older tools. A change that must break them sets a `[requires]`
  feature or a new major version, and fails loudly.
- Compression is not decided. Since the block table gives each record's length, compressed
  records can come later without changing the layout.

## Alternatives considered

- **Keep one shared file for every rank.** Rejected. It is simplest, but writers on different
  nodes contend for Lustre's stripe locks unless every region is aligned to the stripe size,
  and HDF5's subfiling measured 1.2–6× over a shared file.
- **One file per rank.** Rejected. Thousands of files per output time load the metadata server.
- **HDF5 or ADIOS2.** Rejected by ADR-0001 and ADR-0034. Their layouts informed this one.
- **Keep the ghost cells.** Rejected. The solver regenerates them, so they only cost space.
- **A strict reader that refuses any unknown field.** Rejected. Every added field would break
  every older tool, which is what the maintainer asked to avoid.
- **A reader that ignores everything it does not know.** Rejected. A real incompatibility, such
  as compressed records, would then be misread silently. `[requires]` makes it fail.
- **Write the exact solution as an output.** Rejected by the maintainer: an exact or reference
  solution can be costly and sparse, and is no part of the simulation. The viewer evaluates it
  from the problem's definition (point 5).
- **Other names.** "Snapshots" is easily confused with checkpoints; "results" already means the
  numbers that `results_version` versions; "reductions" means sums in `kernels::reduce`;
  "extracts" (ParaView Catalyst, Ascent) is unfamiliar; "history" (Athena++) read oddly.

## Evidence

- Athena++'s restart files and AthenaK's `.bin` and restart files store fixed-size block records
  at offsets computed from the block's ID, after a header and a block list, as nami does
  ([Athena++ restart](https://github.com/PrincetonUniversity/athena/blob/master/src/outputs/restart.cpp),
  [AthenaK outputs](https://ias-astrophysics.github.io/athenak-docs/outputs.html)).
- Ghost cells: Athena++ leaves them out of analysis outputs by default, Parthenon too, and
  Cholla never writes them
  ([Athena++ outputs](https://github.com/PrincetonUniversity/athena/wiki/Outputs),
  [Parthenon outputs](https://parthenon-hpc-lab.github.io/parthenon/develop/src/outputs.html),
  [Cholla output](https://github.com/cholla-hydro/cholla/wiki/Output)).
- One file per node: ADIOS2's default aggregation writes one subfile per node, and on GPFS "a
  single writer per node is better"
  ([ADIOS2 aggregation](https://adios2.readthedocs.io/en/latest/advanced/aggregation.html)).
  HDF5's subfiling driver, about one subfile per node, measured 1.2–6× over a shared file
  ([HDF Group](https://www.hdfgroup.org/wp-content/uploads/2022/09/HDF5-Subfiling-VFD.pdf)).
- Lustre grants locks per stripe, so non-overlapping writes in a shared stripe conflict
  ([CUG 2019](https://cug.org/proceedings/cug2019_proceedings/includes/files/pap136s2-file1.pdf)).
  File per process works "up to a few thousand files"
  ([NERSC](https://www.nersc.gov/users/training/courses/online-tutorials/introduction-to-scientific-i-o/?show_all=1)).
- Face-centred fields are where viewers fail: Parthenon's are "not supported" in ParaView and
  VisIt, and AMReX's plotfiles take cell-centred data only
  ([AMReX IO](https://amrex-codes.github.io/amrex/docs_html/IO.html)).
- The variable metadata follows openPMD's mesh records
  ([standard](https://github.com/openPMD/openPMD-standard/blob/latest/STANDARD.md)). The rule for
  unknown content follows PNG's split between critical and ancillary chunks. A record's length
  in the block table follows Zarr's shard index
  ([spec](https://zarr-specs.readthedocs.io/en/latest/v3/codecs/sharding-indexed/index.html)).
- The maintainer's answers in the viewer planning of 2026-12-16 and 2026-12-17.
