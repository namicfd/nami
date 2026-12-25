//! The shallow water equations over a bed, along x or y of the unit cube, as a problem binary
//! (ADR-0037, ADR-0041).
//!
//! The problem, its keys and its profiles live in the library, in `solver::shallow`, so that its
//! tests run the same problem (`crates/solver/tests/shallow_example.rs`). Run it with
//! `cargo run --locked --example shallow -- run <config>`, or `check <config>`, and a configuration
//! such as a dam break:
//!
//! ```toml
//! [mesh]
//! cells_x = 64
//! cells_y = 1
//! cells_z = 1
//! boundary = "outflow"
//!
//! [time]
//! courant = 0.45
//! end = 0.1
//!
//! [memory]
//! budget_bytes = 1048576
//!
//! [run]
//! directory = "shallow-run"
//!
//! [output.restart]
//! kind = "checkpoint"
//! time_interval = 0.05
//!
//! [output.log]
//! kind = "scalars"
//! step_interval = 1
//!
//! [scheme]
//! reconstruction = "PLM MC"
//! riemann_solver = "hydrostatic HLLE"
//! integrator = "SSP-RK2"
//!
//! [shallow]
//! gravity = 9.8
//! profile = "dam break"
//! jump = 0.5
//! left_depth = 1.0
//! left_u = 0.0
//! left_v = 0.5
//! right_depth = 0.7
//! right_u = 0.0
//! right_v = -0.25
//! ```
//!
//! It writes the checkpoints `shallow-run/restart/000000.ndf` to `000002.ndf` and the totals of
//! every step to `shallow-run/log.jsonl`. The outputs hold the conserved variables `h`, the depth,
//! `hu` and `hv`, the momenta along x and y, and `b`, the height of the bed.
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
