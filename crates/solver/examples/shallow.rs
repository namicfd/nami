//! The shallow water equations over a bed, along x or y of the unit cube, as a problem binary
//! (ADR-0037, ADR-0041).
//!
//! The problem, its keys and its profiles live in the library, in `solver::shallow`, so that its
//! tests run the same problem (`crates/solver/tests/shallow_example.rs`).
//!
//! `crates/solver/examples/dam_break.toml` is a configuration of a dam break. From the root of the
//! checkout, this runs it:
//!
//! ```sh
//! bazel/bazel.sh run --config=release //crates/solver:shallow_example -- \
//!   run crates/solver/examples/dam_break.toml
//! ```
//!
//! It writes checkpoints to `runs/dam_break/restart/`, from `000000.ndf` on, and the totals of
//! every step to `runs/dam_break/log.jsonl`. `check` in the place of `run` only checks the
//! configuration.
//!
//! The outputs hold the conserved variables `h`, the depth, `hu` and `hv`, the momenta along x and
//! y, and `b`, the height of the bed.
//!
//! `--set key=value` changes a value for one run. This one compares another scheme with hydrostatic
//! HLLE, in a directory of its own, and the viewer overlays the two:
//!
//! ```sh
//! bazel/bazel.sh run --config=release //crates/solver:shallow_example -- \
//!   run crates/solver/examples/dam_break.toml \
//!   --set 'scheme.riemann_solver="hydrostatic LLF"' --set 'run.directory="runs/dam_break_llf"'
//! bazel/bazel.sh run --config=release //apps/viewer -- open runs/dam_break runs/dam_break_llf
//! ```
//!
//! The profile `dam break` starts from the `left_*` state below the position `jump` and the
//! `right_*` state above it, over a flat bed. The velocity u is along the active axis, x or y, and
//! v along the other one; z is the vertical, and the solver refuses it as the active axis. The
//! other profiles take no key but `gravity`, and want `boundary = "periodic"`: `lake over a bump`
//! and `lake over a step` are water at rest with a level surface, `shear wave` is a smooth
//! transverse velocity that water of a uniform depth and velocity carries along, and `steady flow`
//! is the subcritical flow over a bump. `solver::shallow` has their formulas. The keys have no
//! default, so a configuration gives the values of the dam break whichever profile it names.
//!
//! The example compiles every shallow water combination of `solver::problem::COMBINATIONS`, and the
//! `scheme` keys choose one (`solver::cli`, ADR-0035, point 2), spelt as the table of
//! combinations, `reference::combinations::TABLE`, spells its components: the reconstruction
//! `donor cell`, `PLM minmod`, `PLM van Leer` or `PLM MC`, the Riemann solver `hydrostatic LLF` or
//! `hydrostatic HLLE`, and the integrator `forward Euler` with donor cell, or `SSP-RK2` or
//! `SSP-RK3` with PLM. `time.courant` may go up to 1 with donor cell and up to ½ with PLM.

use std::process::ExitCode;

use solver::cli;
use solver::shallow::Combinations;

fn main() -> ExitCode {
    cli::main_compiled(Combinations)
}
