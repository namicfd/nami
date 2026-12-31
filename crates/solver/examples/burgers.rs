//! Inviscid Burgers' equation along one axis of the unit cube, as a problem binary (ADR-0037,
//! ADR-0041).
//!
//! The problem, its keys and its profiles live in the library, in `solver::burgers`, so that its
//! tests run the same problem (`crates/solver/tests/burgers_example.rs`).
//!
//! `crates/solver/examples/rarefaction.toml` is a configuration of a transonic rarefaction. From
//! the root of the checkout, this runs it:
//!
//! ```sh
//! bazel/bazel.sh run --config=release //crates/solver:burgers_example -- \
//!   run crates/solver/examples/rarefaction.toml
//! ```
//!
//! It writes checkpoints to `runs/rarefaction/restart/`, from `000000.ndf` on, and the totals of
//! every step to `runs/rarefaction/log.jsonl`. `check` in the place of `run` only checks the
//! configuration.
//!
//! `--set key=value` changes a value for one run. This one compares another scheme with the exact
//! Riemann solver, in a directory of its own, and the viewer overlays the two:
//!
//! ```sh
//! bazel/bazel.sh run --config=release //crates/solver:burgers_example -- \
//!   run crates/solver/examples/rarefaction.toml \
//!   --set 'scheme.riemann_solver="LLF"' --set 'run.directory="runs/rarefaction_llf"'
//! bazel/bazel.sh run --config=release //apps/viewer -- open runs/rarefaction runs/rarefaction_llf
//! ```
//!
//! The profile `riemann` starts from `state_a` on [0, ½) and `state_b` on [½, 1); that of
//! `rarefaction.toml` opens a transonic rarefaction at ½. The profile `smooth` starts from
//! `offset` + `bump` · 16 x² (1 − x)². The keys have no default, so a configuration gives the
//! values of both.
//!
//! The example compiles every Burgers combination of `solver::problem::COMBINATIONS`, and the
//! `scheme` keys choose one (`solver::cli`, ADR-0035, point 2), spelt as the table of
//! combinations, `reference::combinations::TABLE`, spells its components: the reconstruction
//! `donor cell`, `PLM minmod`, `PLM van Leer` or `PLM MC`, the Riemann solver `LLF`, `HLLE` or
//! `exact`, and the integrator `forward Euler` with donor cell, or `SSP-RK2` or `SSP-RK3` with
//! PLM. `time.courant` may go up to ⅓ with LLF. With HLLE it may go up to ½, and with the exact
//! solver up to 1 with donor cell and up to ½ with PLM.

use std::process::ExitCode;

use solver::burgers::Combinations;
use solver::cli;

fn main() -> ExitCode {
    cli::main_compiled(Combinations)
}
