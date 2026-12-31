//! Linear advection along one axis of the unit cube, as a problem binary (ADR-0037, ADR-0041).
//!
//! The scalar u moves with the constant speed a along the one active axis, with periodic
//! boundaries, from one of the two initial profiles that the M0 plan gives this example
//! (`docs/exec-plans/active/m0-advection/plan.md`, task `m0-cli`):
//!
//! - `smooth`: u₀(x) = 16 x² (1 − x)², which is C² across the periodic wrap;
//! - `pulse`: 1 on [`advection.pulse_start`, `advection.pulse_end`), and 0 elsewhere.
//!
//! Each cell starts from the exact average of the profile over the cell.
//!
//! The problem, its keys and its profiles live in the library, in `solver::advection`, so that a
//! test runs the same problem (`crates/solver/tests/example_configurations.rs`).
//!
//! `crates/solver/examples/pulse.toml` is a configuration of a square pulse that crosses the domain
//! once. From the root of the checkout, this runs it:
//!
//! ```sh
//! bazel/bazel.sh run --config=release //crates/solver:advection_example -- \
//!   run crates/solver/examples/pulse.toml
//! ```
//!
//! It writes checkpoints to `runs/pulse/restart/`, from `000000.ndf` on, and the totals of every
//! step to `runs/pulse/log.jsonl`. `check` in the place of `run` only checks the configuration.
//!
//! `--set key=value` changes a value for one run. This one compares another scheme with PLM MC,
//! in a directory of its own, and the viewer overlays the two:
//!
//! ```sh
//! bazel/bazel.sh run --config=release //crates/solver:advection_example -- \
//!   run crates/solver/examples/pulse.toml \
//!   --set 'scheme.reconstruction="PLM minmod"' --set 'run.directory="runs/pulse_minmod"'
//! bazel/bazel.sh run --config=release //apps/viewer -- open runs/pulse runs/pulse_minmod
//! ```
//!
//! `advection.speed` is a along the active axis, of either sign and not zero. The keys have no
//! default, so a configuration of the smooth profile gives the edges of the pulse too; they lie
//! in [0, 1], the start below the end.
//!
//! The example compiles every advection combination of `solver::problem::COMBINATIONS`, and the
//! `scheme` keys choose one (`solver::cli`, ADR-0035, point 2), spelt as the table of
//! combinations, `reference::combinations::TABLE`, spells its components: the reconstruction
//! `donor cell`, `PLM minmod`, `PLM van Leer` or `PLM MC`, the Riemann solver `LLF` or `HLLE`,
//! and the integrator `forward Euler` with donor cell, or `SSP-RK2` or `SSP-RK3` with PLM. PLM
//! takes `time.courant` up to ½, donor cell up to 1.

use std::process::ExitCode;

use solver::advection::Combinations;
use solver::cli;

fn main() -> ExitCode {
    cli::main_compiled(Combinations)
}
