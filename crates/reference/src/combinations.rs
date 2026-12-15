//! The table of the combinations that the configuration can select (ADR-0042, point 1).
//!
//! Every selectable combination is verified. Each has one row here that names it and declares
//! its [`Properties`], and the checks follow from those (`crate::checks`). The implementer names
//! the combination; `reference`, which a code owner reviews, decides what it claims. A lookup of
//! a combination with no row fails with an `ERROR` line, so a new combination cannot be wired in
//! without a row.

use core::fmt;

use crate::contract::{Boundary, Method, Properties};

/// The name of a combination: one choice of each component, as the implementer names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combination<'name> {
    /// The equation system, such as `advection`.
    pub system: &'name str,
    /// The reconstruction of face states from cell averages, such as `donor cell`.
    pub reconstruction: &'name str,
    /// The Riemann solver, which turns two face states into one flux, such as `LLF`.
    pub riemann_solver: &'name str,
    /// The time integrator, such as `forward Euler`.
    pub integrator: &'name str,
    /// The coordinates of the mesh, such as `Cartesian`.
    pub coordinates: &'name str,
    /// The boundary conditions of the run, such as `periodic`.
    pub boundaries: &'name str,
}

impl fmt::Display for Combination<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { system, reconstruction, riemann_solver, integrator, coordinates, boundaries } =
            self;
        write!(
            f,
            "{system} / {reconstruction} / {riemann_solver} / {integrator} / {coordinates} / \
             {boundaries}",
        )
    }
}

/// One row of the table: a supported combination and what it claims.
#[derive(Clone, Copy, Debug)]
pub struct Row {
    /// The combination the row is for.
    pub combination: Combination<'static>,
    /// What the combination claims, from which its checks follow.
    pub properties: Properties,
}

/// The supported combinations, one row each.
///
/// M0 has one (`docs/exec-plans/active/m0-advection/plan.md`, `reference-suite`): linear
/// advection with donor-cell reconstruction, the LLF flux and forward Euler on a Cartesian mesh
/// with periodic boundaries. It is first order: donor cell with the upwind flux is upwind, whose
/// modified equation has the leading error term `D u_xx` with D = |a| Δx (1 − ν)/2, O(Δx) (FVM
/// §8.6). It is monotone for ν ≤ 1: each new average is the convex combination
/// (1 − ν) ūᵢ + ν ūᵢ₋₁ for a > 0 (FVM §4.4). So it is TVD too (Harten 1983): in Harten's
/// incremental form its coefficients are ν and 0, in [0, 1]. Its method, donor cell with forward
/// Euler, gives it the derived error ceiling of order 1, 1.5 t D ‖u₀″‖₁.
pub const TABLE: [Row; 1] = [Row {
    combination: Combination {
        system: "advection",
        reconstruction: "donor cell",
        riemann_solver: "LLF",
        integrator: "forward Euler",
        coordinates: "Cartesian",
        boundaries: "periodic",
    },
    properties: Properties {
        formal_order: 1,
        monotone: true,
        tvd: true,
        method: Method::DonorCellForwardEuler,
        boundaries: &[Boundary::Periodic],
    },
}];

/// A combination that has no row in [`TABLE`]. Its `Display` is the `ERROR` line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissingRow<'name> {
    /// The combination that was looked up.
    pub combination: Combination<'name>,
}

impl fmt::Display for MissingRow<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ERROR combinations: `{}` has no row in the table of combinations; reference decides \
             what a combination claims, so add its row to crates/reference/src/combinations.rs \
             for a code owner to review (ADR-0042, point 1)",
            self.combination,
        )
    }
}

/// The properties that the row of `combination` declares, or the missing row.
///
/// # Errors
///
/// [`MissingRow`] if [`TABLE`] has no row for `combination`, compared field by field.
pub fn lookup<'name>(combination: &Combination<'name>) -> Result<Properties, MissingRow<'name>> {
    assert!(!combination.system.is_empty(), "a combination names its system");
    let mut found: Option<Properties> = None;
    for row in &TABLE {
        if row.combination == *combination {
            assert!(found.is_none(), "the table has at most one row for {combination}");
            found = Some(row.properties);
        }
    }
    found.ok_or(MissingRow { combination: *combination })
}

#[cfg(test)]
mod tests {
    use super::{Combination, TABLE, lookup};
    use crate::contract::{Boundary, Method};

    /// The M0 combination, as the plan names it.
    const M0_COMBINATION: Combination<'static> = Combination {
        system: "advection",
        reconstruction: "donor cell",
        riemann_solver: "LLF",
        integrator: "forward Euler",
        coordinates: "Cartesian",
        boundaries: "periodic",
    };

    // Goal: a combination the table does not know fails with a greppable `ERROR` line that
    // names it, so an implementer cannot wire in a combination whose claims reference has not
    // decided. Method: look up the M0 combination with PLM reconstruction (planned for M0b, no
    // row yet), and with each other field changed alone.
    #[test]
    fn a_combination_without_a_row_fails() {
        let plm = Combination { reconstruction: "PLM", ..M0_COMBINATION };
        let missing = lookup(&plm).expect_err("PLM has no row");
        let line = missing.to_string();
        assert!(line.starts_with("ERROR "), "the failure is an ERROR line: {line}");
        assert!(line.contains("advection / PLM / LLF"), "the line names the combination: {line}");
        assert!(!line.contains('\n'), "the failure is one line: {line}");
        let variants = [
            Combination { system: "Burgers", ..M0_COMBINATION },
            Combination { riemann_solver: "HLLE", ..M0_COMBINATION },
            Combination { integrator: "RK2", ..M0_COMBINATION },
            Combination { coordinates: "cylindrical", ..M0_COMBINATION },
            Combination { boundaries: "reflecting", ..M0_COMBINATION },
        ];
        for variant in variants {
            assert!(lookup(&variant).is_err(), "{variant} has no row");
        }
    }

    // Goal: the one M0 row claims what the plan says: formal order 1, monotone, periodic
    // boundaries, so the checks it selects are the ones the plan derives. Method: look the M0
    // combination up and compare its properties; the table has exactly that one row.
    #[test]
    fn the_m0_row_declares_order_one_monotone_periodic() {
        assert_eq!(TABLE.len(), 1, "M0 has one combination");
        let properties = lookup(&M0_COMBINATION).expect("the M0 combination has a row");
        assert_eq!(properties.formal_order, 1, "donor cell with LLF is first order");
        assert!(properties.monotone, "upwind is monotone for ν ≤ 1");
        assert!(properties.tvd, "upwind is TVD for ν ≤ 1, as a monotone scheme");
        assert_eq!(properties.method, Method::DonorCellForwardEuler, "donor cell, forward Euler");
        assert_eq!(properties.boundaries, [Boundary::Periodic], "M0 has periodic boundaries only");
    }
}
