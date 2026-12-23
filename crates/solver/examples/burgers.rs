//! Inviscid Burgers' equation along one axis of the unit cube, as a problem binary (ADR-0037,
//! ADR-0041).
//!
//! The problem, its keys and its profiles live in the library, in `solver::burgers`, so that its
//! tests run the same problem (`crates/solver/tests/burgers_example.rs`). Run it with
//! `cargo run --locked --example burgers -- run <config>`, or `check <config>`, and a
//! configuration such as:
//!
//! ```toml
//! [mesh]
//! cells_x = 64
//! cells_y = 1
//! cells_z = 1
//! boundary = "periodic"
//!
//! [time]
//! courant = 0.3
//! end = 0.25
//!
//! [memory]
//! budget_bytes = 1048576
//!
//! [run]
//! directory = "burgers-run"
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
//! reconstruction = "donor cell"
//! riemann_solver = "exact"
//! integrator = "forward Euler"
//!
//! [burgers]
//! profile = "riemann"
//! offset = 1.0
//! bump = 0.5
//! state_a = -1.0
//! state_b = 1.0
//! ```
//!
//! It writes the checkpoints `burgers-run/restart/000000.ndf` to `000002.ndf` and the totals of
//! every step to `burgers-run/log.jsonl`.
//!
//! The profile `riemann` starts from `state_a` on [0, ½) and `state_b` on [½, 1); the one above
//! opens a transonic rarefaction at ½. The profile `smooth` starts from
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
