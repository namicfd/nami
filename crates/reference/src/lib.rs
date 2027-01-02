//! Numerical references for nami (ADR-0007).
//!
//! This crate is code-owned: every change needs a human review (ADR-0008). A reference lands
//! before the feature it tests, and is written by a different agent session from the one
//! implementing that feature. The modules hold the references of milestone M0
//! (`docs/exec-plans/active/m0-advection/plan.md`), for Burgers' equation of M1
//! (`docs/exec-plans/active/m1-burgers/plan.md`), for the Euler equations of M2
//! (`docs/exec-plans/active/m2-euler/plan.md`), for the shallow water equations of M3
//! (`docs/exec-plans/active/m3-shallow-water/plan.md`), and for runs of these two systems with
//! several active axes, of M4 (`docs/exec-plans/active/m4-multi-dimensional/plan.md`):
//!
//! - [`thresholds`]: every test tolerance, as a documented constant;
//! - [`contract`]: one contract per equation system (ADR-0042): the [`contract::Scheme`] trait that
//!   a scheme of linear advection implements and the [`contract::Problem`] that a check sets up for
//!   it, Burgers' [`contract::BurgersScheme`] and [`contract::BurgersProblem`], Euler's
//!   [`contract::EulerScheme`] and [`contract::EulerProblem`], shallow water's
//!   [`contract::ShallowWaterScheme`] and [`contract::ShallowWaterProblem`], and the
//!   [`contract::Properties`] that a combination declares;
//! - [`combinations`]: the table of the combinations that the configuration can select, one row
//!   each with its properties;
//! - [`checks`]: the generic checks that the declared properties select, from the invariants and
//!   the symmetry and determinism tiers of ADR-0007, which compare a scheme's runs with each other
//!   and with the problem's data, each check that several systems share written once for them, but
//!   for advection's own wave-speed bound, and the boundary checks that the declared boundary types
//!   select, of which translation invariance, which compares two runs, is written once too;
//! - [`advection`]: the exact cell averages of linear advection, and its checks: moved correctly,
//!   the observed order, the error ceiling and the periodic check compare with the exact averages;
//! - [`burgers`]: the exact cell averages of inviscid Burgers' equation, a smooth profile and three
//!   Riemann problems, and the checks against them of milestone M1
//!   (`docs/exec-plans/active/m1-burgers/plan.md`): moved correctly, the shock position, the
//!   transonic rarefaction, the observed order and the error ceiling;
//! - [`euler`]: the exact solution of the Riemann problem of the Euler equations and its cell
//!   averages for seven problems, five of them Toro's tests, the exact cell averages of three
//!   smooth waves ([`euler::smooth`]), and the checks against them of milestone M2: moved
//!   correctly, the shock position and the outflow boundary on Riemann problems, and the observed
//!   order and the error ceiling on the smooth waves;
//! - [`shallow_water`]: the exact solution of the Riemann problem of the shallow water equations
//!   over a flat bed and its cell averages for five problems, the exact cell averages of two smooth
//!   waves over a flat bed and of two solutions over a bed that is not flat, and the checks against
//!   them of milestone M3: moved correctly, the shock position and the outflow boundary on Riemann
//!   problems, and the observed order and, where one is recorded, the error ceiling on the others;
//!   and the transverse momentum of one of the last two with a uniform transverse velocity;
//! - [`multi_axis`]: the contract of a run in a box, with several active axes, for the Euler and
//!   the shallow water equations ([`multi_axis::BoxScheme`]), and the generic checks on it: those
//!   that a run along one axis has too, the embedding of a problem of fewer axes, the rotation of a
//!   plane, uniform flow, and the lake at rest over a hill.
//!
//! Manufactured solutions and reference data are planned to live here too. Every reference is to be
//! anchored to something outside the agent swarm, such as published tables (Toro), generated source
//! terms (from a planned generator, `tools/reference-gen/`, with `SymPy`), or independent reference
//! data (`PyClaw`) with a provenance file.
//!
//! It depends on nothing but `base`, so that it shares no code with what it checks beyond `base`
//! (`xtask/tests/crate_graph.rs` checks it).
#![warn(
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc
)]
#![doc(test(attr(deny(warnings))))]

pub mod advection;
pub mod burgers;
pub mod checks;
pub mod combinations;
pub mod contract;
pub mod euler;
pub mod multi_axis;
pub mod shallow_water;
pub mod thresholds;
