//! The Euler equations of gas dynamics along one axis of the unit cube, as a problem binary
//! (ADR-0037, ADR-0041).
//!
//! The problem, its keys and its profiles live in the library, in `solver::euler`, so that its
//! tests run the same problem (`crates/solver/tests/euler_example.rs`). Run it with
//! `cargo run --locked --example euler -- run <config>`, or `check <config>`, and a configuration
//! such as Sod's shock tube:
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
//! end = 0.25
//!
//! [memory]
//! budget_bytes = 1048576
//!
//! [run]
//! directory = "euler-run"
//!
//! [output.restart]
//! kind = "checkpoint"
//! time_interval = 0.125
//!
//! [output.log]
//! kind = "scalars"
//! step_interval = 1
//!
//! [scheme]
//! reconstruction = "PLM MC"
//! riemann_solver = "HLLC"
//! integrator = "SSP-RK2"
//!
//! [euler]
//! gamma = 1.4
//! profile = "shock tube"
//! jump = 0.5
//! left_density = 1.0
//! left_u = 0.0
//! left_v = 0.0
//! left_w = 0.0
//! left_pressure = 1.0
//! right_density = 0.125
//! right_u = 0.0
//! right_v = 0.0
//! right_w = 0.0
//! right_pressure = 0.1
//! wave_density = 0.5
//! wave_v = 0.0
//! wave_w = 0.0
//! ```
//!
//! It writes the checkpoints `euler-run/restart/000000.ndf` to `000002.ndf` and the totals of every
//! step to `euler-run/log.jsonl`. The outputs hold the conserved variables `density`,
//! `momentum_x`, `momentum_y`, `momentum_z` and `energy`.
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
