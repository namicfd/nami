//! The table of the combinations that the configuration can select (ADR-0042, point 1).
//!
//! Every selectable combination is verified. Each has one row here that names it and declares
//! its [`Properties`], and the checks follow from those (`crate::checks`). The implementer names
//! the combination; `reference`, which a code owner reviews, decides what it claims. A lookup of
//! a combination with no row fails with an `ERROR` line, so a new combination cannot be wired in
//! without a row.

use core::fmt;

use crate::contract::{Boundary, Limiter, Method, Properties, SspRungeKutta, System};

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

/// The supported combinations, one row each. M0's row comes first.
///
/// M0 has one ([`M0_ROW`]). M0b (`docs/exec-plans/active/m0b-higher-order/plan.md`, open
/// question 2, option (b)) adds thirteen: donor cell with HLLE under forward Euler
/// ([`DONOR_CELL_HLLE_ROW`]), and PLM with each of the minmod, van Leer and MC limiters, with
/// LLF or HLLE, under SSP-RK2 or SSP-RK3 ([`plm`]). It has no PLM row under forward Euler, which
/// is second order in space and first order in time, and no donor-cell row under an SSP
/// Runge–Kutta integrator, which is first order in space with a multi-stage integrator.
pub const TABLE: [Row; 14] = [
    M0_ROW,
    DONOR_CELL_HLLE_ROW,
    plm(Limiter::Minmod, "LLF", SspRungeKutta::Two),
    plm(Limiter::Minmod, "LLF", SspRungeKutta::Three),
    plm(Limiter::Minmod, "HLLE", SspRungeKutta::Two),
    plm(Limiter::Minmod, "HLLE", SspRungeKutta::Three),
    plm(Limiter::VanLeer, "LLF", SspRungeKutta::Two),
    plm(Limiter::VanLeer, "LLF", SspRungeKutta::Three),
    plm(Limiter::VanLeer, "HLLE", SspRungeKutta::Two),
    plm(Limiter::VanLeer, "HLLE", SspRungeKutta::Three),
    plm(Limiter::MonotonizedCentral, "LLF", SspRungeKutta::Two),
    plm(Limiter::MonotonizedCentral, "LLF", SspRungeKutta::Three),
    plm(Limiter::MonotonizedCentral, "HLLE", SspRungeKutta::Two),
    plm(Limiter::MonotonizedCentral, "HLLE", SspRungeKutta::Three),
];

/// M0's row (`docs/exec-plans/active/m0-advection/plan.md`, `reference-suite`): linear advection
/// with donor-cell reconstruction, the LLF flux and forward Euler on a Cartesian mesh with
/// periodic boundaries.
///
/// It is first order: donor cell with the upwind flux is upwind, whose modified equation has
/// the leading error term `D u_xx` with D = |a| Δx (1 − ν)/2, O(Δx) (FVM §8.6). It is monotone
/// for ν ≤ 1: each new average is the convex combination (1 − ν) ūᵢ + ν ūᵢ₋₁ for a > 0
/// (FVM §4.4). So it is TVD too (Harten 1983): in Harten's incremental form its coefficients are
/// ν and 0, in [0, 1]. Its method, donor cell with forward Euler, gives it the derived error
/// ceiling of order 1, 1.5 t D ‖u₀″‖₁.
const M0_ROW: Row = Row {
    combination: Combination {
        system: "advection",
        reconstruction: "donor cell",
        riemann_solver: "LLF",
        integrator: "forward Euler",
        coordinates: "Cartesian",
        boundaries: "periodic",
    },
    properties: Properties {
        system: System::Advection,
        formal_order: 1,
        monotone: true,
        tvd: true,
        method: Method::DonorCellForwardEuler,
        boundaries: &[Boundary::Periodic],
    },
};

/// Donor cell with the HLLE flux and forward Euler, on a Cartesian mesh with periodic
/// boundaries.
///
/// HLLE (Einfeldt 1988; Toro §10.3) uses b⁺ = max(upper, 0) and b⁻ = min(lower, 0) of the
/// wave-speed bounds. For linear advection both bounds are a·n, so one of b⁺ and b⁻ is 0 and
/// b⁺ b⁻ = 0. The flux `(b⁺ f(U_L) − b⁻ f(U_R) + b⁺ b⁻ (U_R − U_L)) / (b⁺ − b⁻)` is then the
/// flux of the left state for a·n > 0 and of the right state for a·n < 0: the upwind flux, as
/// LLF's is. So in exact arithmetic the scheme is M0's upwind scheme, and its claims are
/// [`M0_ROW`]'s, derived there: first order, monotone and TVD for ν ≤ 1. Its method is donor
/// cell with forward Euler, so its margins and its error ceiling are M0's too. The margins
/// cover HLLE's roundings: for a > 0, b⁺ = a and b⁻ = 0 are exact, the terms with b⁻ are an
/// exact 0, and what is left rounds three times (`f(U_L) = a u_L`, its product with b⁺, and
/// the quotient by b⁺ − b⁻ = a), so it errs by at most 3u |a| M, with M = max |ū|. That is below
/// the j = 5 roundings of the LLF flux that `crate::thresholds::OVERSHOOT_CONSTANT` counts, and a <
/// 0 is the mirror case.
const DONOR_CELL_HLLE_ROW: Row = Row {
    combination: Combination { riemann_solver: "HLLE", ..M0_ROW.combination },
    properties: M0_ROW.properties,
};

/// The row of PLM with `limiter` and the `riemann_solver` flux, advanced by `integrator`, on a
/// Cartesian mesh with periodic boundaries. The reconstruction is named `PLM minmod`,
/// `PLM van Leer` or `PLM MC`, and the integrator `SSP-RK2` or `SSP-RK3`.
///
/// - **Formal order 2.** Away from the extrema of smooth data each limiter's slope is u′ Δx +
///   O(Δx²), and PLM with such a slope is second order in space (van Leer 1979; FVM §6.8–6.12).
///   SSP-RK2 and SSP-RK3 are second and third order in time (Shu and Osher 1988), and the step is
///   Δt = ν Δx / |a|, so the scheme is second order. MC and van Leer clip the slope only near the
///   extrema, and their rows may fall short of 2 by δ = 0.1 on the finest pair. Minmod's slope is
///   one of the one-sided differences over the whole profile, and its observed order approaches 2
///   slowly, so its rows may fall short by δ = 0.2 (ADR-20261215-2128, rule 6).
/// - **Not monotone.** A monotone scheme is at most first order (Harten, Hyman and Lax 1976).
/// - **TVD for ν ≤ ½.** Each limiter lies in Sweby's TVD region, 0 ≤ φ(r) ≤ 2 and 0 ≤ φ(r)/r ≤ 2
///   (Sweby 1984), so the incremental coefficient of Harten's lemma of one forward-Euler step lies
///   in [0, 2ν], and the step is TVD for ν ≤ ½ (Harten 1983). SSP-RK2 and SSP-RK3 are convex
///   combinations of forward-Euler steps, with SSP coefficient 1, so they keep that bound at the
///   same ν (Gottlieb and Shu 1998). The references run at ν = `crate::thresholds::COURANT_NUMBER`
///   = 0.45, below ½.
/// - **The flux does not enter.** For linear advection LLF and HLLE are both the upwind flux in
///   exact arithmetic ([`DONOR_CELL_HLLE_ROW`]), so a limiter and an integrator claim the same with
///   either.
///
/// Its method is PLM with `limiter` and `integrator`, which picks its margins, its order
/// shortfall and its error ceiling of order 2, one per limiter and integrator, measured as
/// ADR-20261215-2128 allows (`crate::thresholds::ERROR_CEILING_PLM_MINMOD_SSP_RK2` and its
/// neighbours).
const fn plm(limiter: Limiter, riemann_solver: &'static str, integrator: SspRungeKutta) -> Row {
    assert!(
        matches!(riemann_solver.as_bytes(), b"LLF" | b"HLLE"),
        "a PLM row's Riemann solver is LLF or HLLE, the two that are upwind for advection",
    );
    let method = Method::Plm { limiter, integrator };
    let reconstruction = match limiter {
        Limiter::Minmod => "PLM minmod",
        Limiter::VanLeer => "PLM van Leer",
        Limiter::MonotonizedCentral => "PLM MC",
    };
    let integrator_name = match integrator {
        SspRungeKutta::Two => "SSP-RK2",
        SspRungeKutta::Three => "SSP-RK3",
    };
    let properties =
        Properties { formal_order: 2, monotone: false, tvd: true, method, ..M0_ROW.properties };
    assert!(
        !properties.monotone || properties.formal_order == 1,
        "a monotone scheme is at most first order (Harten, Hyman and Lax 1976)",
    );
    Row {
        combination: Combination {
            reconstruction,
            riemann_solver,
            integrator: integrator_name,
            ..M0_ROW.combination
        },
        properties,
    }
}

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
    use crate::checks::{Check, select};
    use crate::contract::{Boundary, Limiter, Method, SspRungeKutta};

    /// The M0 combination, as the plan names it.
    const M0_COMBINATION: Combination<'static> = Combination {
        system: "advection",
        reconstruction: "donor cell",
        riemann_solver: "LLF",
        integrator: "forward Euler",
        coordinates: "Cartesian",
        boundaries: "periodic",
    };

    /// The names of M0b's limited reconstructions, each with its limiter, as the plan fixes them.
    const PLM_LIMITERS: [(&str, Limiter); 3] = [
        ("PLM minmod", Limiter::Minmod),
        ("PLM van Leer", Limiter::VanLeer),
        ("PLM MC", Limiter::MonotonizedCentral),
    ];

    /// The names of M0b's integrators, each with its SSP Runge–Kutta method.
    const SSP_INTEGRATORS: [(&str, SspRungeKutta); 2] =
        [("SSP-RK2", SspRungeKutta::Two), ("SSP-RK3", SspRungeKutta::Three)];

    /// The Riemann solvers of M0 and M0b.
    const RIEMANN_SOLVERS: [&str; 2] = ["LLF", "HLLE"];

    // Goal: a combination the table does not know fails with a greppable `ERROR` line that
    // names it, so an implementer cannot wire in a combination whose claims reference has not
    // decided. Method: look up PLM minmod under forward Euler (a component with a row, in a
    // combination that open question 2 leaves out), and the M0 combination with each other
    // field changed alone: the integrator to SSP-RK2, which M0b gives no donor-cell row, and
    // the Riemann solver to HLLC, which no row names.
    #[test]
    fn a_combination_without_a_row_fails() {
        let plm = Combination { reconstruction: "PLM minmod", ..M0_COMBINATION };
        let missing = lookup(&plm).expect_err("PLM under forward Euler has no row");
        let line = missing.to_string();
        assert!(line.starts_with("ERROR "), "the failure is an ERROR line: {line}");
        assert!(
            line.contains("advection / PLM minmod / LLF / forward Euler"),
            "the line names the combination: {line}",
        );
        assert!(!line.contains('\n'), "the failure is one line: {line}");
        let variants = [
            Combination { system: "Burgers", ..M0_COMBINATION },
            Combination { riemann_solver: "HLLC", ..M0_COMBINATION },
            Combination { integrator: "SSP-RK2", ..M0_COMBINATION },
            Combination { coordinates: "cylindrical", ..M0_COMBINATION },
            Combination { boundaries: "reflecting", ..M0_COMBINATION },
        ];
        for variant in variants {
            assert!(lookup(&variant).is_err(), "{variant} has no row");
        }
    }

    // Goal: the M0 row claims what the plan says: formal order 1, monotone, TVD, periodic
    // boundaries, so the checks it selects are the ones the plan derives. Method: look the M0
    // combination up and compare its properties; it is the table's first row, which the tests
    // of `crate::checks` and `crate::advection` take as M0's.
    #[test]
    fn the_m0_row_declares_order_one_monotone_periodic() {
        assert_eq!(TABLE[0].combination, M0_COMBINATION, "M0's row comes first");
        let properties = lookup(&M0_COMBINATION).expect("the M0 combination has a row");
        assert_eq!(properties.formal_order, 1, "donor cell with LLF is first order");
        assert!(properties.monotone, "upwind is monotone for ν ≤ 1");
        assert!(properties.tvd, "upwind is TVD for ν ≤ 1, as a monotone scheme");
        assert_eq!(properties.method, Method::DonorCellForwardEuler, "donor cell, forward Euler");
        assert_eq!(properties.boundaries, [Boundary::Periodic], "M0 has periodic boundaries only");
    }

    // Goal: each PLM row claims what the plan derives: formal order 2, not monotone, TVD,
    // periodic, with the method of its own limiter and integrator, which picks its ceiling; and
    // `select` accepts the claim and runs both TVD checks on it. Method: look up every PLM
    // reconstruction with every Riemann solver and SSP integrator, by the names the plan fixes.
    #[test]
    fn the_plm_rows_declare_order_two_and_tvd() {
        let mut rows = 0_u32;
        for (reconstruction, limiter) in PLM_LIMITERS {
            for riemann_solver in RIEMANN_SOLVERS {
                rows += assert_plm_rows(reconstruction, limiter, riemann_solver);
            }
        }
        assert_eq!(rows, 12, "three limiters, two Riemann solvers and two integrators");
    }

    /// Asserts the claims of the rows of `reconstruction` with `limiter` and `riemann_solver`,
    /// under each SSP integrator, and returns how many rows it checked.
    fn assert_plm_rows(reconstruction: &str, limiter: Limiter, riemann_solver: &str) -> u32 {
        let mut rows = 0_u32;
        for (integrator, ssp) in SSP_INTEGRATORS {
            let combination =
                Combination { reconstruction, riemann_solver, integrator, ..M0_COMBINATION };
            let properties = lookup(&combination).expect("every PLM combination has a row");
            assert_eq!(properties.formal_order, 2, "{combination} is second order");
            assert!(!properties.monotone, "{combination} is above first order");
            assert!(properties.tvd, "{combination} is TVD for ν ≤ ½");
            let method = Method::Plm { limiter, integrator: ssp };
            assert_eq!(properties.method, method, "{combination} names its own method");
            assert_eq!(properties.boundaries, [Boundary::Periodic], "{combination}");
            let checks = select(&properties);
            assert!(checks.contains(&Check::TotalVariation { method }), "{combination}");
            assert!(checks.contains(&Check::MaximumPrinciple { method }), "{combination}");
            rows += 1;
        }
        rows
    }

    // Goal: donor cell with HLLE and forward Euler claims what M0's row claims, since HLLE is
    // the upwind flux for linear advection: order 1, monotone, TVD, periodic. Method: look it up
    // and compare its properties with M0's, field by field.
    #[test]
    fn the_hlle_forward_euler_row_declares_order_one_monotone() {
        let hlle = Combination { riemann_solver: "HLLE", ..M0_COMBINATION };
        let properties = lookup(&hlle).expect("donor cell with HLLE has a row");
        assert_eq!(properties.formal_order, 1, "donor cell with HLLE is first order");
        assert!(properties.monotone, "it is upwind, monotone for ν ≤ 1");
        assert!(properties.tvd, "a monotone scheme is TVD");
        assert_eq!(properties.method, Method::DonorCellForwardEuler, "donor cell, forward Euler");
        assert_eq!(properties.boundaries, [Boundary::Periodic], "periodic boundaries only");
        let m0_properties = lookup(&M0_COMBINATION).expect("the M0 combination has a row");
        assert_eq!(properties, m0_properties, "HLLE claims what LLF claims for linear advection");
    }

    // Goal: every component that M0b adds appears in a row under the name the plan fixes, and
    // the table holds the fourteen combinations of open question 2's option (b) and no others.
    // Method: count the rows that use each name, check that every row is distinct, and that no
    // row pairs a PLM reconstruction with forward Euler or donor cell with an SSP integrator.
    #[test]
    fn every_m0b_component_has_a_row() {
        assert_eq!(TABLE.len(), 14, "M0's row, donor cell with HLLE and twelve PLM rows");
        let uses = |name: &str| {
            TABLE
                .iter()
                .filter(|row| {
                    let Combination { reconstruction, riemann_solver, integrator, .. } =
                        row.combination;
                    [reconstruction, riemann_solver, integrator].contains(&name)
                })
                .count()
        };
        for (name, _) in PLM_LIMITERS {
            assert_eq!(uses(name), 4, "{name}: two Riemann solvers times two integrators");
        }
        assert_eq!(uses("HLLE"), 7, "HLLE: six PLM rows and donor cell");
        for (name, _) in SSP_INTEGRATORS {
            assert_eq!(uses(name), 6, "{name}: three limiters times two Riemann solvers");
        }
        for (position, row) in TABLE.iter().enumerate() {
            let combination = row.combination;
            let distinct =
                TABLE.iter().take(position).all(|other| other.combination != combination);
            assert!(distinct, "{combination} has one row");
            let donor_cell = combination.reconstruction == "donor cell";
            let forward_euler = combination.integrator == "forward Euler";
            assert_eq!(donor_cell, forward_euler, "{combination}: option (b) pairs them");
            assert_eq!(combination.system, "advection", "{combination}: M0b advects only");
        }
    }
}
