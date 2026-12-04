# Mutants C spike: throwaway prototype

The code behind `docs/research/mutants-c-spike.md` (#405). This branch is never merged. Nothing
here follows the repository's rules: it is a measurement harness.

- `schemata/`: rewrites one source file into a mutant schema. It reads cargo-mutants' own
  mutants (`--list --json`) and compiles each one in behind `crate::__spike::m(id)` or
  `crate::__spike::sel(&[ids])`. It uses syn, quote and proc-macro2, which are already in the
  workspace's `Cargo.lock`, and builds offline.
- `spike_rt.rs`: the runtime switch that is added to the scratch copy's `lib.rs`. It reads
  `off`, `run <id>` or `trace <dir>` from a control file whose absolute path is baked in, so
  children whose environment a test cleared see the same mode.
- `drive.py`: `prep` (copy the tree to `/tmp/spike-B-<name>`, rewrite, build, drop the mutants
  that break the build, round by round), `trace` (run each test alone and record which mutants
  it reaches), and `run full|selected[-imm]` (test every placed mutant against the whole suite
  or only the tests that reach it; `-imm` adds nextest's `--max-fail=1:immediate`).
- `compare.py`: compares a run with a cargo-mutants baseline (`outcomes.json`).

To reproduce, on a checkout of `6e92148`, copy this directory to `target/spike/`, then:

```sh
(cd target/spike/schemata && cargo build --release --offline)
cargo mutants -f xtask/src/json.rs -f xtask/src/hook.rs -j 2 --test-tool nextest \
  --cargo-arg=--locked --minimum-test-timeout 120 --timeout-multiplier 0 --no-shuffle \
  -o target/spike/baseline-xtask
python3 target/spike/drive.py prep xtask2 xtask -f xtask/src/json.rs -f xtask/src/hook.rs
python3 target/spike/drive.py trace xtask2
python3 target/spike/drive.py run xtask2 selected-imm
python3 target/spike/drive.py run xtask2 full-imm
python3 target/spike/compare.py xtask2 baseline-xtask
```

The other two samples work the same way, with `-j 1` for cargo-mutants:

- `lints.rs`: the filter `-f xtask/src/ratchet/dialect/lints.rs`, state `lints2`, baseline
  `baseline-lints`;
- `kernels`: the filter `-p kernels` (`prep kernels kernels -p kernels`), baseline
  `baseline-kernels`.

The runs without immediate stop are `run <name> full` and `run <name> selected`. The
report's figures with the wait-mode fail-fast come from the first builds (`xtask`, `lints`),
made before `blame` read only error diagnostics. To recreate those builds, let `blame` read
every `-->` location in the build output again. The cargo-mutants side run with immediate
stop adds `--shard 0/3 --cargo-test-arg=--max-fail=1:immediate` to the `lints.rs` baseline.
