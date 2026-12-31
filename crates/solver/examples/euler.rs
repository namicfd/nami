//! The Euler equations of gas dynamics along one axis of the unit cube, as a problem binary
//! (ADR-0037, ADR-0041).
//!
//! The problem, its keys and its profiles live in the library, in `solver::euler`, so that its
//! tests run the same problem (`crates/solver/tests/euler_example.rs`).
//!
//! `crates/solver/examples/sod.toml` is a configuration of Sod's shock tube. From the root of the
//! checkout, this runs it:
//!
//! ```sh
//! bazel/bazel.sh run --config=release //crates/solver:euler_example -- \
//!   run crates/solver/examples/sod.toml
//! ```
//!
//! It writes checkpoints to `runs/sod/restart/`, from `000000.ndf` on, and the totals of every
//! step to `runs/sod/log.jsonl`. `check` in the place of `run` only checks the configuration.
//!
//! The outputs hold the conserved variables `density`, `momentum_x`, `momentum_y`, `momentum_z` and
//! `energy`.
//!
//! `--set key=value` changes a value for one run. This one compares another scheme with HLLC,
//! in a directory of its own, and the viewer overlays the two:
//!
//! ```sh
//! bazel/bazel.sh run --config=release //crates/solver:euler_example -- \
//!   run crates/solver/examples/sod.toml \
//!   --set 'scheme.riemann_solver="LLF"' --set 'run.directory="runs/llf"'
//! bazel/bazel.sh run --config=release //apps/viewer -- open runs/sod runs/llf
//! ```
//!
//! The profile `shock tube` starts from the `left_*` state below x = `jump` and the `right_*` state
//! above it. The velocity u is along the active axis, and v and w along the next two in cyclic
//! order. The profile `wave` is smooth and wants `boundary = "periodic"`: with
//! φ = 16 x² (1 − x)², its density is 1 + `wave_density` · φ, its velocity
//! (1, `wave_v` · φ, `wave_w` · φ) and its pressure 1. The profile `shu-osher` is Shu and Osher's
//! problem on [0, 1], which takes no key of its own, and is meant for `gamma = 1.4`,
//! `boundary = "outflow"` and `end = 0.18`. The keys have no default, so a configuration gives the
//! values of every profile.
//!
//! The example compiles every Euler combination of `solver::problem::COMBINATIONS`, and the
//! `scheme` keys choose one (`solver::cli`, ADR-0035, point 2), spelt as the table of
//! combinations, `reference::combinations::TABLE`, spells its components: the reconstruction
//! `donor cell`, `PLM minmod`, `PLM van Leer` or `PLM MC`, the Riemann solver `LLF`, `HLLE` or
//! `HLLC`, and the integrator `forward Euler` with donor cell, or `SSP-RK2` or `SSP-RK3` with PLM.
//! `time.courant` may go up to 1 with donor cell and up to ½ with PLM.

use std::process::ExitCode;

use solver::cli;
use solver::euler::Combinations;

fn main() -> ExitCode {
    cli::main_compiled(Combinations)
}
