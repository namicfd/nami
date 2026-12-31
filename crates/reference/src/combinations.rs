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
    /// The boundary conditions that the combination runs with: `periodic`, or
    /// `periodic and outflow` for one that runs with either.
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
    /// The Courant number ν up to which the row's doc comment proves every claim of the row, in
    /// (0, 1]: the largest the solver may step the combination at. ν is Δt |a| / Δx
    /// for linear advection, Δt max |ū| / Δx for Burgers' equation and Δt max(|ū| + c) / Δx for
    /// the Euler and the shallow water equations, with the maximum over the state each step starts
    /// from. A row of either system claims no bound on its solution, and its limit is the one that
    /// its doc comment proves on the linearised system.
    pub courant_limit: f64,
}

impl Row {
    /// The Courant number ν up to which a run with `axes_active` active axes is stepped: the row's
    /// [`courant_limit`](Self::courant_limit) divided by their number d.
    ///
    /// ν is the largest of Δt max(|ūₐ| + c) / Δxₐ over the active axes a. With one active axis the
    /// limit is the row's own, bit for bit.
    ///
    /// **Why.** The scheme is unsplit: a forward-Euler stage takes the differences of the fluxes
    /// along every active axis from one state. So with δₐ the difference along the axis a,
    /// U′ = U − Σₐ (Δt/Δxₐ) δₐ = (1/d) Σₐ [U − d (Δt/Δxₐ) δₐ].
    ///
    /// That is the mean of d stages in 1D, each at d times the Courant number. Each of them is
    /// within what the row proves in 1D when dν is at most the row's limit.
    ///
    /// **What it proves.** A row of a system proves its limit on the linearised equations, field by
    /// field, and the axes do not share their fields: the matrices Aₐ of the fluxes do not commute.
    /// They do share a symmetriser, so let U be the variables in which every Aₐ is symmetric. The
    /// dissipation Dₐ has the eigenvectors of Aₐ, and in each field its eigenvalue β is at least
    /// the size |α| of that of Aₐ and at most the signal speed sₐ. The bed's source, linearised,
    /// does not depend on the water, so it drops out of the difference of two solutions. With λ =
    /// d Δt/Δxₐ, a bracket weighs its values by symmetric matrices, which add to the identity:
    ///
    /// - donor cell weighs the averages of the cell and its two neighbours along the axis by I −
    ///   λDₐ and ½λ (Dₐ ± Aₐ);
    /// - PLM weighs the four face states beside the cell's two faces by ½I − ½λ (Dₐ ± Aₐ) and ½λ
    ///   (Dₐ ± Aₐ).
    ///
    /// None has a negative eigenvalue when dν is at most the row's limit, 1 for donor cell and ½
    /// for PLM. For such matrices Mₖ and any values uₖ, |Σ Mₖuₖ|² ≤ Σ uₖ·Mₖuₖ. Summed over the
    /// cells of a periodic grid, the matrices that weigh one value add up again, which gives:
    ///
    /// - donor cell: Σ |U′|² ≤ Σ |U|², so the linearised scheme is stable in L2;
    /// - PLM: Σ |U′|² is at most the sum over the cells of the mean of |face state|² over a cell's
    ///   2d face states. That bounds a stage by its face states and not by the averages, so it is
    ///   no proof of stability. An SSP Runge–Kutta step is a convex combination of such stages.
    ///
    /// **What it does not prove.** No bound holds cell by cell, as one does in 1D for each field:
    /// at a single cell the norm can grow. Nor does anything follow for the nonlinear scheme at
    /// a strong shock, which holds in 1D too. The runs of the references are the evidence
    /// there.
    ///
    /// **What it costs.** PLM may step at ν ≤ ¼ with two active axes and at ν ≤ ⅙ with three. The
    /// limit is what this argument supports, not the largest stable ν.
    ///
    /// # Panics
    ///
    /// If the row's system does not run with `axes_active` active axes: Euler has up to three,
    /// shallow water up to two, as z is its vertical, and the scalar laws have one.
    #[must_use]
    pub fn courant_limit_for(&self, axes_active: u32) -> f64 {
        let system = self.properties.system;
        let most = match system {
            System::Advection | System::Burgers => 1,
            System::ShallowWater => 2,
            System::Euler => 3,
        };
        assert!(axes_active >= 1, "a run has an active axis");
        assert!(axes_active <= most, "{system} runs with at most {most} active axes");
        let limit = self.courant_limit / f64::from(axes_active);
        assert!(limit > 0.0, "a run steps forward");
        assert!(limit <= self.courant_limit, "more axes never allow a longer step");
        limit
    }
}

/// The supported combinations, one row each: M0's row first, then M0b's, M1's, M2's and M3's.
///
/// M0 has one (`M0_ROW`). M0b (`docs/exec-plans/active/m0b-higher-order/plan.md`, open
/// question 2, option (b)) adds thirteen: donor cell with HLLE under forward Euler
/// (`DONOR_CELL_HLLE_ROW`), and PLM with each of the minmod, van Leer and MC limiters, with
/// LLF or HLLE, under SSP-RK2 or SSP-RK3 (`plm`). It has no PLM row under forward Euler, which
/// is second order in space and first order in time, and no donor-cell row under an SSP
/// Runge–Kutta integrator, which is first order in space with a multi-stage integrator. M1
/// (`docs/exec-plans/active/m1-burgers/plan.md`, decision 1) adds twenty-one for Burgers'
/// equation, paired as M0b's are, with the exact Riemann solver beside LLF and HLLE: donor cell
/// under forward Euler with each of the three (`burgers_donor_cell`), and PLM with each
/// limiter and each of the three under SSP-RK2 or SSP-RK3 (`burgers_plm`). M2
/// (`docs/exec-plans/active/m2-euler/plan.md`, `m2-reference-rows`) adds twenty-one for the Euler
/// equations, paired the same way, with HLLC in the place of the exact solver: donor cell
/// (`euler_donor_cell`) and PLM (`euler_plm`). M3
/// (`docs/exec-plans/active/m3-shallow-water/plan.md`, `m3-reference-rows`) adds fourteen for the
/// shallow water equations over a bed, paired the same way, with LLF or HLLE between the states of
/// hydrostatic reconstruction: donor cell (`shallow_water_donor_cell`) and PLM
/// (`shallow_water_plm`). It has no row without the hydrostatic step, which changes nothing over a
/// flat bed, and without which either flux is wrong over any other bed.
pub const TABLE: [Row; 70] = [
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
    BURGERS_DONOR_CELL_LLF_ROW,
    BURGERS_DONOR_CELL_HLLE_ROW,
    BURGERS_DONOR_CELL_EXACT_ROW,
    burgers_plm(Limiter::Minmod, "LLF", SspRungeKutta::Two),
    burgers_plm(Limiter::Minmod, "LLF", SspRungeKutta::Three),
    burgers_plm(Limiter::Minmod, "HLLE", SspRungeKutta::Two),
    burgers_plm(Limiter::Minmod, "HLLE", SspRungeKutta::Three),
    burgers_plm(Limiter::Minmod, "exact", SspRungeKutta::Two),
    burgers_plm(Limiter::Minmod, "exact", SspRungeKutta::Three),
    burgers_plm(Limiter::VanLeer, "LLF", SspRungeKutta::Two),
    burgers_plm(Limiter::VanLeer, "LLF", SspRungeKutta::Three),
    burgers_plm(Limiter::VanLeer, "HLLE", SspRungeKutta::Two),
    burgers_plm(Limiter::VanLeer, "HLLE", SspRungeKutta::Three),
    burgers_plm(Limiter::VanLeer, "exact", SspRungeKutta::Two),
    burgers_plm(Limiter::VanLeer, "exact", SspRungeKutta::Three),
    burgers_plm(Limiter::MonotonizedCentral, "LLF", SspRungeKutta::Two),
    burgers_plm(Limiter::MonotonizedCentral, "LLF", SspRungeKutta::Three),
    burgers_plm(Limiter::MonotonizedCentral, "HLLE", SspRungeKutta::Two),
    burgers_plm(Limiter::MonotonizedCentral, "HLLE", SspRungeKutta::Three),
    burgers_plm(Limiter::MonotonizedCentral, "exact", SspRungeKutta::Two),
    burgers_plm(Limiter::MonotonizedCentral, "exact", SspRungeKutta::Three),
    euler_donor_cell("LLF"),
    euler_donor_cell("HLLE"),
    euler_donor_cell("HLLC"),
    euler_plm(Limiter::Minmod, "LLF", SspRungeKutta::Two),
    euler_plm(Limiter::Minmod, "LLF", SspRungeKutta::Three),
    euler_plm(Limiter::Minmod, "HLLE", SspRungeKutta::Two),
    euler_plm(Limiter::Minmod, "HLLE", SspRungeKutta::Three),
    euler_plm(Limiter::Minmod, "HLLC", SspRungeKutta::Two),
    euler_plm(Limiter::Minmod, "HLLC", SspRungeKutta::Three),
    euler_plm(Limiter::VanLeer, "LLF", SspRungeKutta::Two),
    euler_plm(Limiter::VanLeer, "LLF", SspRungeKutta::Three),
    euler_plm(Limiter::VanLeer, "HLLE", SspRungeKutta::Two),
    euler_plm(Limiter::VanLeer, "HLLE", SspRungeKutta::Three),
    euler_plm(Limiter::VanLeer, "HLLC", SspRungeKutta::Two),
    euler_plm(Limiter::VanLeer, "HLLC", SspRungeKutta::Three),
    euler_plm(Limiter::MonotonizedCentral, "LLF", SspRungeKutta::Two),
    euler_plm(Limiter::MonotonizedCentral, "LLF", SspRungeKutta::Three),
    euler_plm(Limiter::MonotonizedCentral, "HLLE", SspRungeKutta::Two),
    euler_plm(Limiter::MonotonizedCentral, "HLLE", SspRungeKutta::Three),
    euler_plm(Limiter::MonotonizedCentral, "HLLC", SspRungeKutta::Two),
    euler_plm(Limiter::MonotonizedCentral, "HLLC", SspRungeKutta::Three),
    shallow_water_donor_cell("hydrostatic LLF"),
    shallow_water_donor_cell("hydrostatic HLLE"),
    shallow_water_plm(Limiter::Minmod, "hydrostatic LLF", SspRungeKutta::Two),
    shallow_water_plm(Limiter::Minmod, "hydrostatic LLF", SspRungeKutta::Three),
    shallow_water_plm(Limiter::Minmod, "hydrostatic HLLE", SspRungeKutta::Two),
    shallow_water_plm(Limiter::Minmod, "hydrostatic HLLE", SspRungeKutta::Three),
    shallow_water_plm(Limiter::VanLeer, "hydrostatic LLF", SspRungeKutta::Two),
    shallow_water_plm(Limiter::VanLeer, "hydrostatic LLF", SspRungeKutta::Three),
    shallow_water_plm(Limiter::VanLeer, "hydrostatic HLLE", SspRungeKutta::Two),
    shallow_water_plm(Limiter::VanLeer, "hydrostatic HLLE", SspRungeKutta::Three),
    shallow_water_plm(Limiter::MonotonizedCentral, "hydrostatic LLF", SspRungeKutta::Two),
    shallow_water_plm(Limiter::MonotonizedCentral, "hydrostatic LLF", SspRungeKutta::Three),
    shallow_water_plm(Limiter::MonotonizedCentral, "hydrostatic HLLE", SspRungeKutta::Two),
    shallow_water_plm(Limiter::MonotonizedCentral, "hydrostatic HLLE", SspRungeKutta::Three),
];

/// The rows of the shallow water equations over a bed with HLLC between the states of hydrostatic
/// reconstruction (`docs/exec-plans/active/m4-multi-dimensional/plan.md`, `m4-reference-rows`).
///
/// They are paired as M3's are: donor cell under forward Euler (`shallow_water_donor_cell`) and PLM
/// with each limiter under SSP-RK2 or SSP-RK3 (`shallow_water_plm`).
///
/// They are complete, and `reference`'s own controls pass every check that they select. Tests hold
/// that for the checks in 1D and on the vortex. The other checks of a box
/// (`crate::multi_axis::checks`) were run on them once, and no test holds those.
///
/// [`TABLE`] does not list them, and [`lookup`] does not find them, until the solver runs them: the
/// plan's `m4-shallow-combinations` lists them there with the solver's combinations.
pub const HYDROSTATIC_HLLC_ROWS: [Row; 7] = [
    shallow_water_donor_cell("hydrostatic HLLC"),
    shallow_water_plm(Limiter::Minmod, "hydrostatic HLLC", SspRungeKutta::Two),
    shallow_water_plm(Limiter::Minmod, "hydrostatic HLLC", SspRungeKutta::Three),
    shallow_water_plm(Limiter::VanLeer, "hydrostatic HLLC", SspRungeKutta::Two),
    shallow_water_plm(Limiter::VanLeer, "hydrostatic HLLC", SspRungeKutta::Three),
    shallow_water_plm(Limiter::MonotonizedCentral, "hydrostatic HLLC", SspRungeKutta::Two),
    shallow_water_plm(Limiter::MonotonizedCentral, "hydrostatic HLLC", SspRungeKutta::Three),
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
/// ceiling of order 1, 1.5 t D ‖u₀″‖₁. Its Courant limit is 1.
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
        well_balanced: false,
        method: Method::DonorCellForwardEuler,
        boundaries: &[Boundary::Periodic],
    },
    courant_limit: 1.0,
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
const DONOR_CELL_HLLE_ROW: Row =
    Row { combination: Combination { riemann_solver: "HLLE", ..M0_ROW.combination }, ..M0_ROW };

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
///   = 0.45, below ½, the row's Courant limit.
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
    let properties =
        Properties { formal_order: 2, monotone: false, tvd: true, method, ..M0_ROW.properties };
    assert!(
        !properties.monotone || properties.formal_order == 1,
        "a monotone scheme is at most first order (Harten, Hyman and Lax 1976)",
    );
    let combination = Combination { riemann_solver, ..M0_ROW.combination };
    Row { combination: plm_combination(combination, method), properties, courant_limit: 0.5 }
}

/// The donor-cell `combination` with PLM's `method` in its place: the reconstruction named
/// `PLM minmod`, `PLM van Leer` or `PLM MC`, and the integrator `SSP-RK2` or `SSP-RK3`.
const fn plm_combination(
    combination: Combination<'static>,
    method: Method,
) -> Combination<'static> {
    assert!(
        matches!(combination.reconstruction.as_bytes(), b"donor cell"),
        "PLM takes the place of a first-order row's donor cell",
    );
    assert!(
        matches!(combination.integrator.as_bytes(), b"forward Euler"),
        "and an SSP integrator that of its forward Euler",
    );
    let Method::Plm { limiter, integrator: ssp } = method else {
        panic!("a PLM row's method is PLM");
    };
    let reconstruction = match limiter {
        Limiter::Minmod => "PLM minmod",
        Limiter::VanLeer => "PLM van Leer",
        Limiter::MonotonizedCentral => "PLM MC",
    };
    let integrator = match ssp {
        SspRungeKutta::Two => "SSP-RK2",
        SspRungeKutta::Three => "SSP-RK3",
    };
    Combination { reconstruction, integrator, ..combination }
}

/// The row of Burgers' equation ∂u/∂t + ∂(½u²)/∂x = 0 with donor cell, the `riemann_solver`
/// flux and forward Euler, on a Cartesian mesh with periodic boundaries, whose claims hold for
/// ν ≤ `courant_limit`, which each row derives for its flux.
///
/// A step is ūᵢ′ = H(ūᵢ₋₁, ūᵢ, ūᵢ₊₁) = ūᵢ − λ (F(ūᵢ, ūᵢ₊₁) − F(ūᵢ₋₁, ūᵢ)) with f(u) = ½u²,
/// λ = Δt / Δx = ν / M and M the max |ū| of the step's state, so every argument of F lies in
/// [−M, M]. Each of the three fluxes is consistent, F(u, u) = f(u), Lipschitz, non-decreasing in
/// its first argument and non-increasing in its second, and invariant under the mirror image
/// F(a, b) = F(−b, −a), which maps a solution u(x, t) to −u(1 − x, t).
///
/// - **Formal order 1.** Where the data have one sign, as on the smooth profile, HLLE and the exact
///   flux are the upwind flux and LLF's speed is |u| + O(Δx), so the scheme is upwind to leading
///   order, whose modified equation has the error term Δx ∂x(β(u) `u_x`), O(Δx), with β(u) = ½(|u|
///   − ν u²/M) (FVM §8.6; `crate::thresholds::BURGERS_ORDER_ONE_ERROR_COEFFICIENT` derives its L1
///   norm).
/// - **Monotone for ν ≤ `courant_limit`,** and so TVD (Harten 1983), within the range of its
///   initial data, and satisfying a discrete entropy inequality (Crandall and Majda 1980). H is
///   non-decreasing in ūᵢ₋₁ and ūᵢ₊₁ by the monotonicity of F, and in ūᵢ exactly when 1 − λ
///   (∂₁F(ūᵢ, ūᵢ₊₁) − ∂₂F(ūᵢ₋₁, ūᵢ)) ≥ 0, with difference quotients across F's kinks. So the scheme
///   is monotone for ν ≤ M / S, with S the supremum of ∂₁F(u, b) − ∂₂F(a, u) over a, u and b in
///   [−M, M]; above it H decreases in ūᵢ at the states that attain S.
///
/// Its method is donor cell with forward Euler, which picks the Burgers margins and the derived
/// error ceiling of order 1. The Burgers runs step at
/// ν = `crate::thresholds::BURGERS_COURANT_NUMBER` = 3/10, below every row's limit.
const fn burgers_donor_cell(riemann_solver: &'static str, courant_limit: f64) -> Row {
    assert!(
        matches!(riemann_solver.as_bytes(), b"LLF" | b"HLLE" | b"exact"),
        "a Burgers row's Riemann solver is LLF, HLLE or exact",
    );
    assert!(courant_limit > 0.0, "a scheme steps forward at some ν");
    assert!(courant_limit <= 1.0, "no donor-cell row is monotone above ν = 1");
    Row {
        combination: burgers_combination(riemann_solver),
        properties: Properties { system: System::Burgers, ..M0_ROW.properties },
        courant_limit,
    }
}

/// The name of Burgers' equation with donor cell, the `riemann_solver` flux and forward Euler.
const fn burgers_combination(riemann_solver: &'static str) -> Combination<'static> {
    Combination { system: "Burgers", riemann_solver, ..M0_ROW.combination }
}

/// Burgers' equation with donor cell, LLF and forward Euler ([`burgers_donor_cell`]): monotone
/// for ν ≤ ⅓.
///
/// LLF's flux is F(a, b) = ½ (f(a) + f(b)) − ½ s (b − a) with s = max(|a|, |b|). Where |a| > |b|
/// and a > 0, ∂₁F = (3a − b)/2, and where |b| > |a| and b < 0, −∂₂F = (3|b| + a)/2. Elsewhere each
/// is at most ½ (|a| + |b|) ≤ M. At a middle state u > 0 both neighbours below u in size give
/// ∂₁F(u, b) − ∂₂F(a, u) = (3u − b)/2 + ½ (u − a), which tends to 3u as a and b tend to −u, and
/// the other cases give at most 2M. u < 0 is the mirror image. So S = 3M, near u = M with both
/// neighbours near −M, and the row is monotone for ν ≤ ⅓, a bound that the scheme reaches: at
/// ν > ⅓ a cell near M between two neighbours near −M has ∂H/∂ūᵢ near 1 − 3ν < 0.
const BURGERS_DONOR_CELL_LLF_ROW: Row = burgers_donor_cell("LLF", 1.0 / 3.0);

/// Burgers' equation with donor cell, HLLE and forward Euler ([`burgers_donor_cell`]):
/// monotone for ν ≤ ½.
///
/// HLLE's flux, with b⁻ = min(0, a, b) and b⁺ = max(0, a, b), is
/// (b⁺ f(a) − b⁻ f(b) + b⁺ b⁻ (b − a)) / (b⁺ − b⁻): f(a) where a, b ≥ 0, f(b) where a, b ≤ 0,
/// ½ ab at a transonic rarefaction a < 0 < b, and ½ (a² − ab + b²) at a shock b < 0 < a. So ∂₁F
/// is a, 0, ½ b and a + ½ |b| in those four cases, and −∂₂F is 0, |b|, ½ |a| and ½ a + |b|. At a
/// middle state u > 0, ∂₁F(u, b) ≤ u + ½ |b| and −∂₂F(a, u) ≤ ½ |a|, which sum to at most 2M,
/// at u = M with both neighbours at −M. u < 0 is the mirror image. So S = 2M, and the row is
/// monotone for ν ≤ ½, which those states reach: there ∂H/∂ūᵢ = 1 − 2ν.
const BURGERS_DONOR_CELL_HLLE_ROW: Row = burgers_donor_cell("HLLE", 0.5);

/// Burgers' equation with donor cell, the exact Riemann solver and forward Euler
/// ([`burgers_donor_cell`]): Godunov's method, monotone for ν ≤ 1.
///
/// For the convex f with its minimum at 0, the flux of the exact Riemann solution at the face
/// is F(a, b) = max(f(max(a, 0)), f(min(b, 0))) (Godunov's method, FVM §12.1). ∂₁F is max(a, 0)
/// or 0, and −∂₂F is max(−b, 0) or 0, so at a middle state u, ∂₁F(u, b) − ∂₂F(a, u) ≤
/// max(u, 0) + max(−u, 0) = |u| ≤ M. So S = M, and the row is monotone for ν ≤ 1, which a cell
/// at M among positive neighbours reaches: there ∂H/∂ūᵢ = 1 − ν.
const BURGERS_DONOR_CELL_EXACT_ROW: Row = burgers_donor_cell("exact", 1.0);

/// The row of Burgers' equation with PLM with `limiter`, the `riemann_solver` flux (`LLF`,
/// `HLLE` or `exact`) and `integrator`, on a Cartesian mesh with periodic boundaries, named as
/// [`plm`] names advection's. Its Courant limit is ⅓ with LLF and ½ with HLLE or the exact
/// solver, derived below with the notation of [`burgers_donor_cell`].
///
/// A forward-Euler stage is ūᵢ′ = ūᵢ − λ (F(pⱼ₊₁, qⱼ₊₁) − F(pⱼ, qⱼ)), with face j cell i's left
/// face, face j + 1 its right one, pⱼ the left and qⱼ the right state at face j, so that
/// qⱼ = ūᵢ − ½ σᵢ and pⱼ₊₁ = ūᵢ + ½ σᵢ are cell i's own. With Δ⁻ = ūᵢ − ūᵢ₋₁ and
/// Δ⁺ = ūᵢ₊₁ − ūᵢ, each limiter's slope σᵢ is 0 unless Δ⁻ and Δ⁺ have one sign, has their sign,
/// and has (S1) |σᵢ| ≤ 2 min(|Δ⁻|, |Δ⁺|), Sweby's region (Sweby 1984), and (S2)
/// |σᵢ| ≤ ½ |Δ⁻ + Δ⁺|: minmod's min(|Δ⁻|, |Δ⁺|), van Leer's harmonic mean and MC's
/// min(2 |Δ⁻|, 2 |Δ⁺|, ½ |Δ⁻ + Δ⁺|) all do. By (S1) each face state lies between its cell's
/// average and the neighbour's across the face, so in [−M, M], and by (S2) |σᵢ| ≤ M.
///
/// - **Formal order 2,** as [`plm`] derives for advection: away from the extrema of smooth data the
///   slopes are u′ Δx + O(Δx²), the face states differ by O(Δx²), and each flux is consistent and
///   Lipschitz; SSP-RK2 and SSP-RK3 are second and third order in time. The order shortfalls are
///   [`plm`]'s, per limiter, and the measured ceilings are per limiter, solver and integrator
///   (`crate::thresholds::ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2` and its neighbours).
/// - **Not monotone,** being above first order (Harten, Hyman and Lax 1976).
/// - **TVD for ν ≤ M / (2L),** with L a bound on the flux's difference quotients. Splitting the
///   flux difference at F(pⱼ₊₁, qⱼ) gives Harten's incremental form ūᵢ′ = ūᵢ + Cⱼ₊₁ Δ⁺ − Dⱼ Δ⁻,
///   with Cⱼ₊₁ = −λ ℓ₂ ρ⁺ and Dⱼ = λ ℓ₁ ρ⁻. Here ℓ₁ ≥ 0 is the difference quotient of F(·, qⱼ)
///   between pⱼ and pⱼ₊₁, ℓ₂ ≤ 0 that of F(pⱼ₊₁, ·) between qⱼ and qⱼ₊₁, ρ⁻ = (pⱼ₊₁ − pⱼ)/Δ⁻ and ρ⁺
///   = (qⱼ₊₁ − qⱼ)/Δ⁺. By (S1) both ρ lie in [0, 2], and at each face the ρ⁺ of the cell on its
///   left and the ρ⁻ of the cell on its right sum to 2. So the two coefficients of a face sum to at
///   most 2λL, and Harten's lemma (Harten 1983) makes the stage TVD for 2λL ≤ 1.
///   - The exact flux's derivatives are at most M in size: L = M, TVD for ν ≤ ½.
///   - HLLE's and LLF's exceed M only in ∂₁F(a, q) at a > 0 > q (HLLE: a + ½ |q|) and at a > |q|
///     (LLF: a + ½ (a − q)), and in ∂₂F at the mirror image, so take ℓ₁. Where Δ⁻ > 0, a lies in
///     [pⱼ, pⱼ₊₁] and q = qⱼ, so a − q ≤ pⱼ₊₁ − qⱼ = σᵢ ≤ M: ℓ₁ ≤ M for HLLE, since a + ½ |q| ≤ a −
///     q, and ℓ₁ ≤ M + ½ M = 3/2 M for LLF. Where Δ⁻ < 0, σᵢ ≤ 0 puts pⱼ₊₁ ≤ qⱼ: ∂₁F ≤ M for a ≤
///     qⱼ, and over [qⱼ, pⱼ], where pⱼ > qⱼ, its average (F(pⱼ, qⱼ) − f(qⱼ)) / (pⱼ − qⱼ) is ¼ (pⱼ +
///     qⱼ) + ½ max(|pⱼ|, |qⱼ|) ≤ M for LLF and ½ pⱼ ≤ M for HLLE at qⱼ < 0 < pⱼ (elsewhere HLLE's
///     ∂₁F is at most M), so ℓ₁ ≤ M.
///   - So L = M for HLLE, TVD for ν ≤ ½, and L = 3/2 M for LLF, TVD for ν ≤ ⅓. LLF's ⅓ is what this
///     bound proves; it is not shown to be sharp.
/// - **Within the range of the step's averages for ν ≤ ½,** with each flux: the maximum principle,
///   which the TVD claim also selects (`crate::checks::select`). Since ūᵢ = ½ (qⱼ + pⱼ₊₁), the
///   stage is the mean of H₂(qⱼ, pⱼ₊₁, qⱼ₊₁) and H₂(pⱼ, qⱼ, pⱼ₊₁), with H₂(a, u, c) = u − 2λ (F(u,
///   c) − F(a, u)), whose two terms in F(qⱼ, pⱼ₊₁) cancel. H₂ is non-decreasing in a and c, and no
///   face state exceeds the largest average m, so each term is at most H₂(m, u, m) for its own u ≤
///   m, which is at most m:
///   - LLF: u + 2λ s (m − u) ≤ m with s = max(|u|, |m|), for 2λs ≤ 1;
///   - HLLE: u + λ (m − u) |m + u| ≤ m where u and m have one sign, and u + λ (m − u)² ≤ m at u < 0
///     < m, for λ (|u| + |m|) ≤ 1;
///   - exact: as HLLE where u and m have one sign, and u + λ max(u², m²) ≤ m at u < 0 ≤ m, for λ
///     max(|u|, m) ≤ 1;
///
///   all of which hold for 2λM ≤ 1, ν ≤ ½. The least average is the mirror image.
///
/// Each stage starts from states within [−M, M], so λ = ν / M keeps every bound, and SSP-RK2
/// and SSP-RK3 are convex combinations of forward-Euler stages, with SSP coefficient 1, so a step
/// keeps both claims at the same ν (Gottlieb and Shu 1998). The row's Courant limit is the lesser
/// of the two limits: ⅓ for LLF and ½ for HLLE and the exact solver. The Burgers runs step at
/// ν = `crate::thresholds::BURGERS_COURANT_NUMBER` = 3/10, below both.
const fn burgers_plm(
    limiter: Limiter,
    riemann_solver: &'static str,
    integrator: SspRungeKutta,
) -> Row {
    assert!(
        matches!(riemann_solver.as_bytes(), b"LLF" | b"HLLE" | b"exact"),
        "a Burgers PLM row's Riemann solver is LLF, HLLE or exact",
    );
    let courant_limit = if matches!(riemann_solver.as_bytes(), b"LLF") { 1.0 / 3.0 } else { 0.5 };
    let method = Method::Plm { limiter, integrator };
    let properties = Properties {
        system: System::Burgers,
        formal_order: 2,
        monotone: false,
        method,
        ..M0_ROW.properties
    };
    assert!(properties.tvd, "every Burgers PLM row is TVD for ν ≤ its limit");
    assert!(
        !properties.monotone || properties.formal_order == 1,
        "a monotone scheme is at most first order (Harten, Hyman and Lax 1976)",
    );
    let combination = plm_combination(burgers_combination(riemann_solver), method);
    Row { combination, properties, courant_limit }
}

/// The row of the Euler equations of gas dynamics with donor cell, the `riemann_solver` flux
/// (`LLF`, `HLLE` or `HLLC`) and forward Euler, on a Cartesian mesh with periodic or outflow
/// boundaries. Its Courant limit is 1.
///
/// The step is Δt = ν Δx / s with s = max(|ū| + c) over the averages it starts from, and u is the
/// velocity normal to the faces. The three fluxes are those of the M2 plan's Numerics, over the
/// bounds λ⁻ and λ⁺ on the fan of Guermond and Popov (2016), widened to hold both states' ranges.
///
/// - **Formal order 1.** On smooth data the two averages at a face differ from its state by O(Δx),
///   and each flux is consistent and Lipschitz near a uniform state, so the scheme is first order,
///   as forward Euler is. On the entropy wave its leading error is derived, per flux
///   (`crate::thresholds::EULER_ENTROPY_ERROR_COEFFICIENT_LLF` and its neighbours), and picks the
///   row's error ceiling.
/// - **Neither monotone nor TVD.** Both are properties of a scalar law: the exact solution itself
///   leaves the range of its initial data, as the density of Toro's test 5 does between its two
///   shocks. `crate::checks::select` refuses either claim for a system.
/// - **Courant limit 1, on the linearised system.** About a uniform state the equations are ∂U/∂t +
///   A ∂U/∂x = 0, where A has the eigenvalues a = u − c, u (three times) and u + c (Toro ch. 3), s
///   = |u| + c and λ = Δt / Δx = ν / s. Each flux, linearised there, is ½ A (`U_L` + `U_R`) − ½ D
///   (`U_R` − `U_L`), and D has the eigenvectors of A, with an eigenvalue d per field, below. So
///   each field w moves by itself, by
///
///   wᵢ′ = (1 − λd) wᵢ + ½ λ (d + a) wᵢ₋₁ + ½ λ (d − a) wᵢ₊₁.
///
///   For each flux |a| ≤ d ≤ s. The weights sum to 1, and none is negative for λd ≤ 1, so every
///   field stays within the range of its neighbours, and the scheme is stable, for ν ≤ s / max d.
///   Each flux has d = s for the faster acoustic field, |a| = s, so the limit is 1. It is reached:
///   the data (−1)ⁱ in that field is multiplied by 1 − 2ν in each step, and grows for ν > 1.
///   - LLF: as both states tend to the uniform one, p̂ tends to p, so λ⁻ and λ⁺ tend to the two
///     acoustic speeds, and max(|λ⁻|, |λ⁺|) to s. It multiplies `U_R` − `U_L`, so its own change is
///     of second order. d = s for every field.
///   - HLLE: with b⁻ = min(0, u − c) and b⁺ = max(0, u + c), d = ((b⁺ + b⁻) a − 2 b⁺ b⁻) / (b⁺ −
///     b⁻), and d + a = 2 b⁺ (a − b⁻) / (b⁺ − b⁻) and d − a = −2 b⁻ (b⁺ − a) / (b⁺ − b⁻) are not
///     negative, as a lies in [b⁻, b⁺]. d is linear in a, b⁺ at a = b⁺ and −b⁻ at a = b⁻, so it is
///     at most max(b⁺, −b⁻) = s.
///   - HLLC: to first order in the jump, S* and the star pressure are those between two acoustic
///     waves, S* = ½ (`u_L` + `u_R`) − (`p_R` − `p_L`) / (2ρc) and p* = ½ (`p_L` + `p_R`) − ½ ρc
///     (`u_R` − `u_L`); each star density differs from its side by (p* − `p_K`) / c²; and v and w
///     jump at the contact alone. That is the exact solution of the linear Riemann problem, so the
///     flux is the upwind one of each field: d = |a|. The changes of `S_L` and `S_R` multiply S* −
///     `u_K`, and are of second order.
///
/// Nothing here is proven of the nonlinear scheme at a strong shock, where the fan's bound can
/// exceed s, and a face's own Courant number ν. `reference`'s controls keep every state admissible
/// on the plan's reference problems at the runs' ν = `crate::thresholds::COURANT_NUMBER` = 0.45
/// (`crate::euler`), below the limit.
const fn euler_donor_cell(riemann_solver: &'static str) -> Row {
    let properties = Properties {
        system: System::Euler,
        monotone: false,
        tvd: false,
        boundaries: &[Boundary::Periodic, Boundary::Outflow],
        ..M0_ROW.properties
    };
    assert!(properties.formal_order == 1, "donor cell is first order");
    assert!(
        matches!(properties.method, Method::DonorCellForwardEuler),
        "the row's method is donor cell with forward Euler",
    );
    Row { combination: euler_combination(riemann_solver), properties, courant_limit: 1.0 }
}

/// The name of the Euler equations with donor cell, the `riemann_solver` flux and forward Euler.
const fn euler_combination(riemann_solver: &'static str) -> Combination<'static> {
    assert!(
        matches!(riemann_solver.as_bytes(), b"LLF" | b"HLLE" | b"HLLC"),
        "an Euler row's Riemann solver is LLF, HLLE or HLLC",
    );
    Combination {
        system: "Euler",
        riemann_solver,
        boundaries: "periodic and outflow",
        ..M0_ROW.combination
    }
}

/// The row of the Euler equations with PLM with `limiter`, the `riemann_solver` flux (`LLF`,
/// `HLLE` or `HLLC`) and `integrator`, on a Cartesian mesh with periodic or outflow boundaries,
/// named as [`plm`] names advection's. Its Courant limit is ½.
///
/// The slopes are those of the primitive variables ρ, u, v, w and p, each limited by itself.
///
/// - **Formal order 2,** as [`burgers_plm`] derives: away from the extrema of smooth data each
///   slope is q′ Δx + O(Δx²), so both states at a face are its state up to O(Δx²), and each flux is
///   consistent and Lipschitz near a uniform state. The primitive variables of a cell's averages
///   are their own averages up to O(Δx²). SSP-RK2 and SSP-RK3 are second and third order in time.
///   The order shortfalls are [`plm`]'s, per limiter, and the measured ceilings are per limiter,
///   solver and integrator (`crate::thresholds::ERROR_CEILINGS_EULER_PLM`).
/// - **Neither monotone nor TVD,** as [`euler_donor_cell`] says.
/// - **Courant limit ½, on the linearised system** of [`euler_donor_cell`], with its a, d, s and λ.
///   There the primitive variables are a constant matrix times the conserved ones, so a cell's
///   average is the mean of its two face states. With p and q the states on the left and on the
///   right of a face, and faces j and j + 1 at the ends of cell i, a forward-Euler stage is, in
///   each field,
///
///   wᵢ′ = (½ − β⁺) pⱼ₊₁ + (½ − β⁻) qⱼ + β⁺ pⱼ + β⁻ qⱼ₊₁, with β⁺ = ½ λ (d + a) and
///   β⁻ = ½ λ (d − a).
///
///   Both β are non-negative and at most λs = ν, as |a| ≤ d ≤ s. So for ν ≤ ½ each field's new
///   average is a convex combination of its values in the four face states, and the faster acoustic
///   field, whose larger β is ν, needs that ν. Each primitive variable of a face state lies between
///   the averages of the two cells at the face, since |σ| ≤ 2 min(|Δ⁻|, |Δ⁺|) (Sweby 1984).
///   - Where one field alone varies, its stage is TVD for ν ≤ ½. The differences Δ⁻ and Δ⁺ of the
///     primitive variables are then multiples of one eigenvector, and so is the slope, since each
///     limiter is odd and homogeneous of degree 1. So w is reconstructed as a scalar is, no other
///     field appears, and Harten's form in [`burgers_plm`], with the difference quotients ½ (d ± a)
///     of the flux, at most L = s in size, proves TVD for 2λL ≤ 1 (Harten 1983).
///   - Where several fields vary, limiting the primitive variables mixes the fields' slopes, and no
///     such proof holds, even on the linearised system.
///
///   SSP-RK2 and SSP-RK3 are convex combinations of forward-Euler stages, with SSP coefficient 1,
///   so a step keeps the bound at the same ν (Gottlieb and Shu 1998). The ½ is what this argument
///   proves; it is not shown to be sharp for the limited scheme.
///
/// The runs step at ν = `crate::thresholds::COURANT_NUMBER` = 0.45, below the limit, where
/// `reference`'s controls keep every state admissible on the plan's reference problems
/// (`crate::euler`).
const fn euler_plm(
    limiter: Limiter,
    riemann_solver: &'static str,
    integrator: SspRungeKutta,
) -> Row {
    let method = Method::Plm { limiter, integrator };
    let donor_cell = euler_donor_cell(riemann_solver);
    let properties = Properties { formal_order: 2, method, ..donor_cell.properties };
    assert!(!properties.tvd, "no scheme for a system is proven TVD");
    assert!(!properties.monotone, "nor monotone");
    let combination = plm_combination(donor_cell.combination, method);
    Row { combination, properties, courant_limit: 0.5 }
}

/// The row of the shallow water equations over a bed with donor cell, the `riemann_solver` flux
/// (`hydrostatic LLF`, `hydrostatic HLLE` or `hydrostatic HLLC`) and forward Euler, on a Cartesian
/// mesh with periodic or outflow boundaries. Its Courant limit is 1.
///
/// The step is Δt = ν Δx / s with s = max(|ū| + c) over the averages it starts from, c = √(gh), and
/// u the velocity normal to the faces. At a face, hydrostatic reconstruction (Audusse, Bouchut,
/// Bristeau, Klein and Perthame 2004) puts both states over the higher of their two beds, b* =
/// max(`b_L`, `b_R`), and takes the depth h* = h − (b* − b) on each side. LLF, HLLE or HLLC is then
/// the flux between the two, over the M3 plan's bounds λ⁻ and λ⁺ on the fan, and the cell's
/// momentum gains the plan's source S. HLLC has HLLE's fluxes `F_h` and `F_hu` of h and hu, and
/// `F_h` times the v of the side that the water comes from for hv (the M4 plan, Several axes). With
/// η = h + b the surface level, and h, b and h* at the cell's own side of its high and low face:
///
/// S = ½g `h*`²(high) − ½g `h*`²(low) − ½g (h(high) + h(low)) (η(high) − η(low)).
///
/// - **Well balanced.** In a lake at rest u = v = 0 and η is uniform, so h* = η − b* is one depth
///   on both sides of a face. Each flux is consistent, so it is that depth's pressure ½g `h*`² in
///   the momentum and 0 in h and hv. Donor cell has η(high) = η(low), so S is the difference of the
///   two faces' pressures, which is the difference of their fluxes, and the step changes nothing in
///   exact arithmetic. `crate::thresholds::SHALLOW_WATER_LAKE_ROUNDING` counts what rounding adds.
/// - **Formal order 1.** On smooth data h* = h − (b* − b) with b* − b a Lipschitz function of the
///   position times Δx, so both states at a face differ from its state by O(Δx). Each flux is the
///   mean of the two states' own fluxes less a dissipation times their jump, or for hv with HLLC
///   `F_h` times one side's v, so those of h and hv are consistent to first order, as
///   [`euler_donor_cell`]'s are, and so are the part hu² of hu's flux and the dissipation in it.
///   The mean of the two pressures ½g `h*`² at a face, less that of the cell's own side, is ±½ g h*
///   times the jump of η across the face, with h* the mean of the two depths. So in the momentum
///   the pressures and S together leave g h (ηᵢ₊₁ − ηᵢ₋₁)/2 to leading order, which is Δx g h
///   ∂η/∂x, the gradient of the pressure and the bed's force. Forward Euler is first order. On the
///   shear wave the leading error is derived, per flux
///   (`crate::thresholds::SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF` and its like), and picks the
///   row's error ceiling.
/// - **Neither monotone nor TVD.** Both are properties of a scalar law: the exact solution itself
///   leaves the range of its initial data, as the depth does between the two shocks of the plan's
///   problem of that name, 1.167 from 1 and 0.5. `crate::checks::select` refuses either claim for a
///   system.
/// - **Courant limit 1, on the linearised system.** Take water and a bed that differ little from a
///   uniform state over a flat bed. Without the bed's part, h, hu and hv obey ∂U/∂t + A ∂U/∂x = 0,
///   where A has the eigenvalues a = u − c, u and u + c, and s = |u| + c.
///   - The bed adds a term that does not depend on the water. b keeps its value, since its flux is
///     0 and it has no source, so b* − b is a fixed small number on each side of each face. To
///     first order the states h* are the water's own less that number, and so each flux is that
///     over a flat bed and a fixed term, while S is g h (b*(low) − b*(high)), with the uniform
///     state's h. So the difference of two solutions over one bed obeys the scheme over a flat bed,
///     and the bed changes no bound on ν.
///   - Over a flat bed h* = h and S = 0, and the scheme has the form of [`euler_donor_cell`]'s: the
///     flux is ½ A (`U_L` + `U_R`) − ½ D (`U_R` − `U_L`), with an eigenvalue d of D per field, and
///     each field moves by itself, by the convex combination derived there, for ν ≤ s / max d where
///     |a| ≤ d ≤ s.
///   - LLF: as both states tend to the uniform one, the two-rarefaction depth `h_RR` tends to
///     (4c)²/(16g) = h, and so does the plan's ĥ between it and the lesser depth. So λ⁻ and λ⁺ tend
///     to u − c and u + c, and d = max(|λ⁻|, |λ⁺|) = s for every field.
///   - HLLE: with b⁻ = min(0, u − c) and b⁺ = max(0, u + c), d = ((b⁺ + b⁻) a − 2 b⁺ b⁻) / (b⁺ −
///     b⁻), which lies in [|a|, s] for a in [b⁻, b⁺], as derived there, and is s for the faster
///     gravity wave.
///   - HLLC: h and hu do not depend on v, and their flux is HLLE's, so d is HLLE's for both gravity
///     waves. The field that is left is v, at the speed u. To first order the flux of hv is v times
///     the change of `F_h`, plus hu times the change of the v that the water comes with. The first
///     is what h alone carries along, so v obeys the upwind scheme at the speed u, with d = |u|:
///     |a| ≤ d ≤ s. At u = 0 the second is of second order, and v stays, with d = 0.
///   - All have d = s for the faster gravity wave, |a| = s, so the limit is 1. It is reached: the
///     data (−1)ⁱ in that field is multiplied by 1 − 2ν in each step, and grows for ν > 1.
///
/// Since b* ≥ b, h* ≤ h, and the reconstruction raises neither state's |u| + c. Nothing here is
/// proven of the nonlinear scheme at a strong shock or a steep bed, where the fan's bound can
/// exceed s, and a face's own Courant number ν. `reference`'s controls keep every depth positive on
/// the plan's reference problems at the runs' ν = `crate::thresholds::COURANT_NUMBER` = 0.45
/// (`crate::shallow_water`), below the limit.
const fn shallow_water_donor_cell(riemann_solver: &'static str) -> Row {
    let properties = Properties {
        system: System::ShallowWater,
        monotone: false,
        tvd: false,
        well_balanced: true,
        boundaries: &[Boundary::Periodic, Boundary::Outflow],
        ..M0_ROW.properties
    };
    assert!(properties.formal_order == 1, "donor cell is first order");
    assert!(
        matches!(properties.method, Method::DonorCellForwardEuler),
        "the row's method is donor cell with forward Euler",
    );
    Row { combination: shallow_water_combination(riemann_solver), properties, courant_limit: 1.0 }
}

/// The name of the shallow water equations with donor cell, the `riemann_solver` flux and forward
/// Euler. The system is `Shallow`: in lower case, the name that the M3 plan fixes for the example
/// that is to run it (`m3-example`).
const fn shallow_water_combination(riemann_solver: &'static str) -> Combination<'static> {
    assert!(
        matches!(
            riemann_solver.as_bytes(),
            b"hydrostatic LLF" | b"hydrostatic HLLE" | b"hydrostatic HLLC",
        ),
        "a shallow water row's Riemann solver is hydrostatic LLF, HLLE or HLLC",
    );
    Combination {
        system: "Shallow",
        riemann_solver,
        boundaries: "periodic and outflow",
        ..M0_ROW.combination
    }
}

/// The row of the shallow water equations over a bed with PLM with `limiter`, the `riemann_solver`
/// flux (`hydrostatic LLF`, `hydrostatic HLLE` or `hydrostatic HLLC`) and `integrator`, on a
/// Cartesian mesh with periodic or outflow boundaries, named as [`plm`] names advection's. Its
/// Courant limit is ½.
///
/// The slopes are those of h, u, v and b, each limited by itself, and the face states that they
/// give go through [`shallow_water_donor_cell`]'s hydrostatic reconstruction, flux and source, with
/// its notation.
///
/// - **Well balanced.** In a lake at rest the differences of b are those of h negated, and each
///   limiter is odd, so the slopes of h and b are opposite and η keeps its level at both faces of
///   every cell. So again h* = η − b* on both sides of a face, the last term of S is 0, and each
///   stage changes nothing in exact arithmetic, nor does a combination of stages.
/// - **Formal order 2.** Away from the extrema of smooth data each slope is q′ Δx + O(Δx²), so both
///   states at a face are its state up to O(Δx²), h* among them, as b* − b is O(Δx²) there, and the
///   fluxes of h and hv, and the part hu² of hu's flux and the dissipation in it, are second order,
///   as [`euler_plm`]'s are. HLLC's of hv is `F_h` times the mean of the two v, less ½ |`F_h`|
///   times their jump, whose size is O(Δx²) and changes by O(Δx³) from one face to the next, also
///   where `F_h` changes its sign. By [`shallow_water_donor_cell`]'s argument, the pressures and S
///   together leave g h times the difference of the mean levels ½ (`η_L` + `η_R`) at the cell's two
///   faces. Each mean is the level at its face plus Δx² times a smooth function, so the difference
///   is Δx ∂η/∂x + O(Δx³). S is evaluated in every stage, from that stage's own water, so SSP-RK2
///   and SSP-RK3 are second and third order in time. The order shortfalls are [`plm`]'s, per
///   limiter, and the measured ceilings are per limiter, solver and integrator
///   (`crate::thresholds::ERROR_CEILINGS_SHALLOW_WATER_PLM`).
/// - **Neither monotone nor TVD,** as [`shallow_water_donor_cell`] says.
/// - **Courant limit ½, on the linearised system** of [`shallow_water_donor_cell`].
///   - The bed again adds a term that does not depend on the water: to first order the slope of h
///     enters the first two terms of S and the last with opposite signs, and drops out, so S is g h
///     (b*(low) − b*(high)) as there.
///   - Over a flat bed a forward-Euler stage is, in each field, [`euler_plm`]'s convex combination
///     of the field's values in four face states, with weights ½ − ½ λ (d ± a) and ½ λ (d ± a), as
///     that derivation uses only that a cell's average is the mean of its two face states and that
///     |a| ≤ d ≤ s. So ν ≤ ½ keeps every weight from being negative, and the faster gravity wave,
///     with d = |a| = s, needs that ν. The TVD bound where one field alone varies, and the lack of
///     one where several do, carry over as well.
///   - SSP-RK2 and SSP-RK3 are convex combinations of forward-Euler stages, with SSP coefficient 1,
///     so a step keeps the bound at the same ν (Gottlieb and Shu 1998). The ½ is what this argument
///     proves; it is not shown to be sharp for the limited scheme.
///
/// The runs step at ν = `crate::thresholds::COURANT_NUMBER` = 0.45, below the limit, where
/// `reference`'s controls keep every depth positive on the plan's reference problems
/// (`crate::shallow_water`).
const fn shallow_water_plm(
    limiter: Limiter,
    riemann_solver: &'static str,
    integrator: SspRungeKutta,
) -> Row {
    let method = Method::Plm { limiter, integrator };
    let donor_cell = shallow_water_donor_cell(riemann_solver);
    let properties = Properties { formal_order: 2, method, ..donor_cell.properties };
    assert!(properties.well_balanced, "the slopes of h and b cancel in a lake at rest");
    assert!(!(properties.tvd || properties.monotone), "no scheme for a system is proven either");
    let combination = plm_combination(donor_cell.combination, method);
    Row { combination, properties, courant_limit: 0.5 }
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

/// The rows among which a test finds that of a control with the Riemann solver `solver`:
/// [`HYDROSTATIC_HLLC_ROWS`] for theirs, and else [`TABLE`].
#[cfg(test)]
pub(crate) fn rows_with(solver: &str) -> &'static [Row] {
    let rows: &[Row] = if solver == "hydrostatic HLLC" { &HYDROSTATIC_HLLC_ROWS } else { &TABLE };
    let named = rows.iter().any(|row| row.combination.riemann_solver.ends_with(solver));
    assert!(named, "a row has the Riemann solver {solver}");
    assert!(!solver.is_empty(), "a Riemann solver has a name");
    rows
}

#[cfg(test)]
mod tests {
    use super::{Combination, HYDROSTATIC_HLLC_ROWS, Row, TABLE, lookup};
    use crate::checks::{Check, boundary_checks, select};
    use crate::contract::{Boundary, Limiter, Method, SspRungeKutta, System};
    use crate::euler::{EulerCheck, exact_checks};
    use crate::shallow_water::{ShallowWaterCheck, exact_checks as shallow_water_exact_checks};
    use crate::thresholds::{BURGERS_COURANT_NUMBER, COURANT_NUMBER};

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

    /// M1's combination of donor cell, LLF and forward Euler for Burgers' equation, as the plan
    /// names it: M0's with the system `Burgers`.
    const BURGERS_COMBINATION: Combination<'static> =
        Combination { system: "Burgers", ..M0_COMBINATION };

    /// M1's Riemann solvers for Burgers' equation, each with the Courant limit of its donor-cell
    /// row, as the rows derive them.
    const BURGERS_DONOR_CELL_LIMITS: [(&str, f64); 3] =
        [("LLF", 1.0 / 3.0), ("HLLE", 0.5), ("exact", 1.0)];

    /// M1's Riemann solvers for Burgers' equation, each with the Courant limit of its PLM rows,
    /// as the rows derive them.
    const BURGERS_PLM_LIMITS: [(&str, f64); 3] =
        [("LLF", 1.0 / 3.0), ("HLLE", 0.5), ("exact", 0.5)];

    /// M2's combination of donor cell, LLF and forward Euler for the Euler equations: M0's with
    /// the system `Euler` and both boundaries.
    const EULER_COMBINATION: Combination<'static> =
        Combination { system: "Euler", boundaries: "periodic and outflow", ..M0_COMBINATION };

    /// M2's Riemann solvers for the Euler equations, as the plan names them.
    const EULER_RIEMANN_SOLVERS: [&str; 3] = ["LLF", "HLLE", "HLLC"];

    /// M3's Riemann solvers for the shallow water equations, as the plan names them.
    const SHALLOW_WATER_RIEMANN_SOLVERS: [&str; 2] = ["hydrostatic LLF", "hydrostatic HLLE"];

    /// The one row of `combination`, whose properties [`lookup`] returns.
    fn row_of(combination: &Combination<'_>) -> Row {
        let mut rows = TABLE.iter().filter(|row| row.combination == *combination);
        let row = *rows.next().expect("the combination has a row");
        assert!(rows.next().is_none(), "{combination} has one row");
        let properties = lookup(combination).expect("a combination with a row is found");
        assert_eq!(properties, row.properties, "{combination}: lookup returns its row's claims");
        row
    }

    // Goal: a combination the table does not know fails with a greppable `ERROR` line that
    // names it, so an implementer cannot wire in a combination whose claims reference has not
    // decided. Method: look up PLM minmod under forward Euler (a component with a row, in a
    // combination that open question 2 leaves out), and the M0 combination with each other
    // field changed alone: the integrator to SSP-RK2, which M0b gives no donor-cell row, the
    // Riemann solver to HLLC, which only Euler rows name, and the system to Euler, whose rows name
    // both boundaries.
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
            Combination { system: "Euler", ..M0_COMBINATION },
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
    // the table's advection rows are the fourteen combinations of open question 2's option (b)
    // and no others. Method: count the advection rows that use each name, check that every one
    // is distinct, and that none pairs a PLM reconstruction with forward Euler or donor cell
    // with an SSP integrator.
    #[test]
    fn every_m0b_component_has_a_row() {
        let advection = || TABLE.iter().filter(|row| row.combination.system == "advection");
        assert_eq!(advection().count(), 14, "M0's row, donor cell with HLLE and twelve PLM rows");
        let uses = |name: &str| {
            advection()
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
        for (position, row) in advection().enumerate() {
            let combination = row.combination;
            let distinct = advection().take(position).all(|other| other.combination != combination);
            assert!(distinct, "{combination} has one row");
            let donor_cell = combination.reconstruction == "donor cell";
            let forward_euler = combination.integrator == "forward Euler";
            assert_eq!(donor_cell, forward_euler, "{combination}: option (b) pairs them");
            // The name holds by `advection`'s filter, which picks the rows by it; the claimed
            // system, which the filter does not read, is what the second assertion checks.
            assert_eq!(combination.system, "advection", "{combination}: M0b advects only");
            assert_eq!(row.properties.system, System::Advection, "{combination}: and claims so");
        }
    }

    // Goal: each Burgers donor-cell row claims what its doc comment derives: Burgers' equation,
    // formal order 1, monotone and TVD, periodic, donor cell with forward Euler, and the Courant
    // limit of its flux, ⅓ for LLF, ½ for HLLE and 1 for the exact solver; and `select` accepts
    // the claims and runs the entropy check and both TVD checks on them. Method: look up donor
    // cell under forward Euler with each Riemann solver, by the names the plan fixes.
    #[test]
    fn the_burgers_donor_cell_rows_declare_order_one() {
        for (riemann_solver, limit) in BURGERS_DONOR_CELL_LIMITS {
            let combination = Combination { riemann_solver, ..BURGERS_COMBINATION };
            let row = row_of(&combination);
            let properties = row.properties;
            assert_eq!(properties.system, System::Burgers, "{combination} is Burgers' equation");
            assert_eq!(properties.formal_order, 1, "{combination} is first order");
            assert!(properties.monotone, "{combination} is monotone for ν ≤ {limit}");
            assert!(properties.tvd, "{combination} is TVD, as a monotone scheme");
            let method = Method::DonorCellForwardEuler;
            assert_eq!(properties.method, method, "{combination}: donor cell, forward Euler");
            assert_eq!(properties.boundaries, [Boundary::Periodic], "{combination}");
            let declared = row.courant_limit;
            assert_eq!(declared.to_bits(), limit.to_bits(), "{combination}: ν ≤ {limit}");
            let checks = select(&properties);
            assert!(checks.contains(&Check::EntropyDecay { method }), "{combination}");
            assert!(checks.contains(&Check::TotalVariation { method }), "{combination}");
            assert!(checks.contains(&Check::MaximumPrinciple { method }), "{combination}");
        }
    }

    // Goal: each Burgers PLM row claims what its doc comment derives: Burgers' equation, formal
    // order 2, not monotone, TVD, periodic, the method of its own limiter and integrator, and the
    // Courant limit of its flux, ⅓ for LLF and ½ for HLLE and the exact solver; and `select`
    // runs both TVD checks on it and no entropy check. Method: look up every PLM reconstruction
    // with every Burgers Riemann solver and SSP integrator, by the names the plan fixes.
    #[test]
    fn the_burgers_plm_rows_declare_order_two_and_tvd() {
        let mut rows = 0_u32;
        for (reconstruction, limiter) in PLM_LIMITERS {
            for (riemann_solver, limit) in BURGERS_PLM_LIMITS {
                rows += assert_burgers_plm_rows(reconstruction, limiter, riemann_solver, limit);
            }
        }
        assert_eq!(rows, 18, "three limiters, three Riemann solvers and two integrators");
    }

    /// Asserts the claims of the Burgers rows of `reconstruction` with `limiter` and
    /// `riemann_solver`, whose Courant limit is `limit`, under each SSP integrator, and returns
    /// how many rows it checked.
    fn assert_burgers_plm_rows(
        reconstruction: &str,
        limiter: Limiter,
        riemann_solver: &str,
        limit: f64,
    ) -> u32 {
        let mut rows = 0_u32;
        for (integrator, ssp) in SSP_INTEGRATORS {
            let combination =
                Combination { reconstruction, riemann_solver, integrator, ..BURGERS_COMBINATION };
            let row = row_of(&combination);
            let properties = row.properties;
            assert_eq!(properties.system, System::Burgers, "{combination} is Burgers' equation");
            assert_eq!(properties.formal_order, 2, "{combination} is second order");
            assert!(!properties.monotone, "{combination} is above first order");
            assert!(properties.tvd, "{combination} is TVD for ν ≤ {limit}");
            let method = Method::Plm { limiter, integrator: ssp };
            assert_eq!(properties.method, method, "{combination} names its own method");
            assert_eq!(properties.boundaries, [Boundary::Periodic], "{combination}");
            let declared = row.courant_limit;
            assert_eq!(declared.to_bits(), limit.to_bits(), "{combination}: ν ≤ {limit}");
            let checks = select(&properties);
            assert!(checks.contains(&Check::TotalVariation { method }), "{combination}");
            assert!(checks.contains(&Check::MaximumPrinciple { method }), "{combination}");
            assert!(!checks.contains(&Check::EntropyDecay { method }), "{combination}");
            rows += 1;
        }
        rows
    }

    // Goal: every component of M1's Burgers rows appears in a row under the name the plan
    // fixes, and the table's Burgers rows are decision 1's twenty-one combinations and no
    // others: donor cell under forward Euler and PLM with each limiter under SSP-RK2 or SSP-RK3,
    // each with LLF, HLLE and the exact solver. Method: count the Burgers rows that use each
    // name, check that every row of the table is distinct, and that no Burgers row pairs donor
    // cell with an SSP integrator or PLM with forward Euler.
    #[test]
    fn every_m1_component_has_a_row() {
        let burgers = || TABLE.iter().filter(|row| row.combination.system == "Burgers");
        assert_eq!(burgers().count(), 21, "three donor-cell rows and eighteen PLM rows");
        let uses = |name: &str| {
            burgers()
                .filter(|row| {
                    let Combination { reconstruction, riemann_solver, integrator, .. } =
                        row.combination;
                    [reconstruction, riemann_solver, integrator].contains(&name)
                })
                .count()
        };
        assert_eq!(uses("donor cell"), 3, "donor cell: one row per Riemann solver");
        assert_eq!(uses("forward Euler"), 3, "forward Euler: the donor-cell rows");
        for (name, _) in PLM_LIMITERS {
            assert_eq!(uses(name), 6, "{name}: three Riemann solvers times two integrators");
        }
        for (name, _) in BURGERS_DONOR_CELL_LIMITS {
            assert_eq!(uses(name), 7, "{name}: six PLM rows and donor cell");
        }
        for (name, _) in SSP_INTEGRATORS {
            assert_eq!(uses(name), 9, "{name}: three limiters times three Riemann solvers");
        }
        for (position, row) in TABLE.iter().enumerate() {
            let combination = row.combination;
            let distinct =
                TABLE.iter().take(position).all(|other| other.combination != combination);
            assert!(distinct, "{combination} has one row");
        }
        for row in burgers() {
            let combination = row.combination;
            let donor_cell = combination.reconstruction == "donor cell";
            let forward_euler = combination.integrator == "forward Euler";
            assert_eq!(donor_cell, forward_euler, "{combination}: donor cell, forward Euler");
            assert_eq!(row.properties.system, System::Burgers, "{combination}: Burgers' row");
            assert_eq!(combination.coordinates, "Cartesian", "{combination}: Cartesian");
            assert_eq!(combination.boundaries, "periodic", "{combination}: periodic");
        }
    }

    /// The one Euler row of `reconstruction`, `riemann_solver` and `integrator`.
    fn euler_row(reconstruction: &str, riemann_solver: &str, integrator: &str) -> Row {
        let row = row_of(&Combination {
            reconstruction,
            riemann_solver,
            integrator,
            ..EULER_COMBINATION
        });
        assert_eq!(row.properties.system, System::Euler, "{} claims so", row.combination);
        assert_eq!(row.properties.boundaries.len(), 2, "{} has both", row.combination);
        row
    }

    // Goal: each Euler donor-cell row claims what its doc comment derives: the Euler equations,
    // formal order 1, donor cell with forward Euler. Method: look up donor cell under forward
    // Euler with each Riemann solver, by the names the plan fixes.
    #[test]
    fn the_euler_donor_cell_rows_declare_order_one() {
        for riemann_solver in EULER_RIEMANN_SOLVERS {
            let row = euler_row("donor cell", riemann_solver, "forward Euler");
            let properties = row.properties;
            assert_eq!(properties.formal_order, 1, "{} is first order", row.combination);
            let method = Method::DonorCellForwardEuler;
            assert_eq!(properties.method, method, "{}: its method", row.combination);
        }
    }

    // Goal: each Euler PLM row claims what its doc comment derives: the Euler equations, formal
    // order 2, and the method of its own limiter and integrator, which picks its ceilings. Method:
    // look up every PLM reconstruction with every Euler Riemann solver and SSP integrator, by the
    // names the plan fixes.
    #[test]
    fn the_euler_plm_rows_declare_order_two() {
        let mut rows = 0_u32;
        for (reconstruction, limiter) in PLM_LIMITERS {
            for riemann_solver in EULER_RIEMANN_SOLVERS {
                rows += assert_euler_plm_rows(reconstruction, limiter, riemann_solver);
            }
        }
        assert_eq!(rows, 18, "three limiters, three Riemann solvers and two integrators");
    }

    /// Asserts the order and the method of the Euler rows of `reconstruction` with `limiter` and
    /// `riemann_solver` under each SSP integrator, and returns how many rows it checked.
    fn assert_euler_plm_rows(reconstruction: &str, limiter: Limiter, riemann_solver: &str) -> u32 {
        let mut rows = 0_u32;
        for (integrator, ssp) in SSP_INTEGRATORS {
            let row = euler_row(reconstruction, riemann_solver, integrator);
            let properties = row.properties;
            assert_eq!(properties.formal_order, 2, "{} is second order", row.combination);
            let method = Method::Plm { limiter, integrator: ssp };
            assert_eq!(properties.method, method, "{}: its method", row.combination);
            rows += 1;
        }
        rows
    }

    // Goal: every component of M2's Euler rows appears in a row under the name the plan fixes, and
    // the table's Euler rows are the plan's twenty-one combinations and no others: donor cell under
    // forward Euler and PLM with each limiter under SSP-RK2 or SSP-RK3, each with LLF, HLLE and
    // HLLC, which no other system has. Method: count the Euler rows that use each name, check that
    // each is distinct, that none pairs donor cell with an SSP integrator or PLM with forward
    // Euler, and that the four systems' rows are the whole table.
    #[test]
    fn every_m2_component_has_a_row() {
        let euler = || TABLE.iter().filter(|row| row.combination.system == "Euler");
        assert_eq!(euler().count(), 21, "three donor-cell rows and eighteen PLM rows");
        assert_eq!(TABLE.len(), 70, "14 rows of advection, 21 each of M1 and M2, and 14 of M3");
        let uses = |name: &str| {
            euler()
                .filter(|row| {
                    let Combination { reconstruction, riemann_solver, integrator, .. } =
                        row.combination;
                    [reconstruction, riemann_solver, integrator].contains(&name)
                })
                .count()
        };
        assert_eq!(uses("donor cell"), 3, "donor cell: one row per Riemann solver");
        assert_eq!(uses("forward Euler"), 3, "forward Euler: the donor-cell rows");
        for (name, _) in PLM_LIMITERS {
            assert_eq!(uses(name), 6, "{name}: three Riemann solvers times two integrators");
        }
        for name in EULER_RIEMANN_SOLVERS {
            assert_eq!(uses(name), 7, "{name}: six PLM rows and donor cell");
        }
        for (name, _) in SSP_INTEGRATORS {
            assert_eq!(uses(name), 9, "{name}: three limiters times three Riemann solvers");
        }
        for (position, row) in euler().enumerate() {
            let combination = row.combination;
            let distinct = euler().take(position).all(|other| other.combination != combination);
            assert!(distinct, "{combination} has one row");
            let donor_cell = combination.reconstruction == "donor cell";
            let forward_euler = combination.integrator == "forward Euler";
            assert_eq!(donor_cell, forward_euler, "{combination}: donor cell, forward Euler");
            assert_eq!(row.properties.system, System::Euler, "{combination}: Euler's row");
            assert_eq!(combination.coordinates, "Cartesian", "{combination}: Cartesian");
        }
        for row in TABLE.iter().filter(|row| row.combination.riemann_solver == "HLLC") {
            assert_eq!(row.properties.system, System::Euler, "{}: HLLC", row.combination);
        }
    }

    // Goal: every Euler row runs with both boundaries, so that no check of either is left out, and
    // claims neither TVD nor monotone, which are properties of scalar laws. Method: read the claims
    // of each Euler row and the name of its boundaries, and the checks they select: translation
    // invariance for the periodic one, Euler's own for the outflow one, and no bound on a scalar.
    #[test]
    fn every_euler_row_lists_both_boundaries_and_neither_tvd_nor_monotone() {
        let mut rows = 0_u32;
        for row in TABLE.iter().filter(|row| row.properties.system == System::Euler) {
            let (combination, properties) = (row.combination, row.properties);
            let both = [Boundary::Periodic, Boundary::Outflow];
            assert_eq!(properties.boundaries, both, "{combination}: both boundaries");
            assert_eq!(combination.boundaries, "periodic and outflow", "{combination}: its name");
            assert!(!properties.tvd, "{combination}: no system's scheme is proven TVD");
            assert!(!properties.monotone, "{combination}: nor monotone");
            let method = properties.method;
            let generic = select(&properties);
            assert!(generic.contains(&Check::Admissible), "{combination}: admissible states");
            assert!(!generic.contains(&Check::TotalVariation { method }), "{combination}");
            assert!(!generic.contains(&Check::MaximumPrinciple { method }), "{combination}");
            let periodic = boundary_checks(&properties);
            assert_eq!(*periodic, [Check::TranslationInvariance], "{combination}: periodic");
            assert!(exact_checks(&properties).contains(&EulerCheck::Outflow), "{combination}");
            rows += 1;
        }
        assert_eq!(rows, 21, "every Euler row is read");
    }

    /// One field of the Euler or the shallow water equations linearised about a uniform state whose
    /// sound speed or celerity c is 1.
    #[derive(Clone, Copy, Debug)]
    struct Field {
        /// The normal velocity u of the state.
        normal: f64,
        /// The field's speed a: u − 1, u or u + 1.
        speed: f64,
    }

    impl Field {
        /// The fields at u − c, u and u + c for u from −3 to 3 in quarters.
        fn all() -> Box<[Self]> {
            let fields: Box<[Self]> = (-12_i32..=12)
                .map(|quarters| 0.25 * f64::from(quarters))
                .flat_map(|normal| [-1.0, 0.0, 1.0].map(|sound| (normal, normal + sound)))
                .map(|(normal, speed)| Self { normal, speed })
                .collect();
            assert_eq!(fields.len(), 75, "three fields of each of 25 states");
            assert!(fields.iter().all(|field| field.speed.abs() <= 4.0), "|u| + c is at most 4");
            fields
        }

        /// The dissipation d of the flux of `riemann_solver` on the field, as the doc comments of
        /// `euler_donor_cell` and `shallow_water_donor_cell` derive it.
        fn dissipation(self, riemann_solver: &str) -> f64 {
            let Self { normal, speed } = self;
            let lower = if normal < 1.0 { normal - 1.0 } else { 0.0 };
            let upper = if normal > -1.0 { normal + 1.0 } else { 0.0 };
            assert!(lower < upper, "the bounds hold a sound speed on some side of 0");
            assert!((speed - normal).abs() <= 1.0, "a wave moves through the gas at most at c");
            match riemann_solver {
                "LLF" => normal.abs() + 1.0,
                "HLLE" => ((upper + lower) * speed - 2.0 * (upper * lower)) / (upper - lower),
                "HLLC" => speed.abs(),
                other => {
                    unreachable!("{other} is no Riemann solver of an Euler or a shallow water row")
                }
            }
        }

        /// The largest ν = λs at which a stage of `method` with `riemann_solver` keeps the weights
        /// of its convex combination non-negative on the field: s/d for donor cell, from
        /// 1 − λd ≥ 0, and s/(d + |a|) for PLM, from ½ − ½ λ (d + |a|) ≥ 0.
        fn courant_limit(self, method: Method, riemann_solver: &str) -> f64 {
            let fastest = self.normal.abs() + 1.0;
            let dissipation = self.dissipation(riemann_solver);
            assert!(self.speed.abs() <= dissipation, "{self:?}: no weight of a neighbour is < 0");
            assert!(dissipation <= fastest, "{self:?}: no flux dissipates more than LLF");
            match method {
                Method::DonorCellForwardEuler => fastest / dissipation,
                Method::Plm { .. } => fastest / (dissipation + self.speed.abs()),
            }
        }
    }

    /// The largest ν of [`Field::courant_limit`] on each of [`Field::all`].
    fn limits_of_fields(method: Method, riemann_solver: &str) -> Box<[f64]> {
        let limits: Box<[f64]> = Field::all()
            .into_iter()
            .map(|field| field.courant_limit(method, riemann_solver))
            .collect();
        assert!(!limits.is_empty(), "a system has fields");
        assert!(limits.iter().all(|limit| *limit > 0.0), "every field steps forward");
        limits
    }

    // Goal: each Euler row's Courant limit is the one its doc comment derives on the linearised
    // system, so a limit that is too high or too low fails. Method: for u from −3 to 3 in quarters
    // at c = 1, which holds both signs, the sonic points, and gas at rest, and for the fields at
    // u − c, u and u + c, the largest ν that keeps every weight of the row's convex combination
    // non-negative; the least of them is the row's limit, bit for bit, since the field that sets it
    // has d = |a| = s, all exact in binary, and rounding is monotone for the others.
    #[test]
    fn the_euler_courant_limits_match_their_derivations() {
        let mut rows = 0_u32;
        for row in TABLE.iter().filter(|row| row.properties.system == System::Euler) {
            let limits = limits_of_fields(row.properties.method, row.combination.riemann_solver);
            let least = limits
                .iter()
                .copied()
                .fold(f64::INFINITY, |least: f64, limit| if limit < least { limit } else { least });
            let declared = row.courant_limit;
            assert_eq!(declared.to_bits(), least.to_bits(), "{}: ν ≤ {least}", row.combination);
            let expected: f64 = if row.properties.formal_order == 1 { 1.0 } else { 0.5 };
            assert_eq!(least.to_bits(), expected.to_bits(), "{}: 1 or ½", row.combination);
            rows += 1;
        }
        assert_eq!(rows, 21, "every Euler row is read");
    }

    /// The table's shallow water rows, by the system that they claim.
    fn shallow_water_rows() -> Box<[Row]> {
        let rows: Box<[Row]> = TABLE
            .iter()
            .filter(|row| row.properties.system == System::ShallowWater)
            .copied()
            .collect();
        assert_eq!(rows.len(), 14, "two donor-cell rows and twelve PLM rows");
        let named = TABLE.iter().filter(|row| row.combination.system == "Shallow").count();
        assert_eq!(named, rows.len(), "the rows that claim the system are those that name it");
        rows
    }

    // Goal: every component of M3's rows appears in a row under the name the plan fixes, and the
    // table's shallow water rows are the plan's fourteen combinations and no others: donor cell
    // under forward Euler, of order 1, and PLM with each limiter under SSP-RK2 or SSP-RK3, of order
    // 2, each with hydrostatic LLF and hydrostatic HLLE, which no other system has. The system is
    // `Shallow`, whose lower case is the name the plan fixes for its example to come. Method: look
    // up each combination by its names, compare its order and its method with those the names
    // say, and count the lookups against the table's rows.
    #[test]
    fn every_m3_component_has_a_row() {
        let euler = Method::DonorCellForwardEuler;
        let mut schemes = vec![("donor cell", "forward Euler", euler, 1)];
        for (reconstruction, limiter) in PLM_LIMITERS {
            for (integrator, ssp) in SSP_INTEGRATORS {
                let method = Method::Plm { limiter, integrator: ssp };
                schemes.push((reconstruction, integrator, method, 2));
            }
        }
        assert_eq!(schemes.len(), 7, "donor cell, and three limiters times two integrators");
        let mut found = 0;
        for (reconstruction, integrator, method, order) in schemes {
            for riemann_solver in SHALLOW_WATER_RIEMANN_SOLVERS {
                let row = row_of(&Combination {
                    system: "Shallow",
                    reconstruction,
                    riemann_solver,
                    integrator,
                    coordinates: "Cartesian",
                    boundaries: "periodic and outflow",
                });
                let Row { combination, properties, .. } = row;
                assert_eq!(properties.system, System::ShallowWater, "{combination}: its system");
                assert_eq!(properties.method, method, "{combination}: its method");
                assert_eq!(properties.formal_order, order, "{combination}: its order");
                found += 1;
            }
        }
        assert_eq!(shallow_water_rows().len(), found, "the table has no other row of the system");
        for row in &TABLE {
            let Row { combination, properties, .. } = row;
            let hydrostatic = combination.riemann_solver.starts_with("hydrostatic ");
            let has_a_bed = properties.system == System::ShallowWater;
            assert_eq!(hydrostatic, has_a_bed, "{combination}: a solver over a bed");
        }
    }

    // Goal: every shallow water row claims to keep a lake at rest, runs with both boundaries, and
    // claims neither TVD nor monotone, which are properties of scalar laws, so no check of the bed
    // or of a boundary is left out. Method: read the claims of each row and the name of its
    // boundaries, and the checks they select: the lake at rest, translation invariance for the
    // periodic boundary, shallow water's own for the outflow one, and no bound on a scalar.
    #[test]
    fn every_shallow_water_row_is_well_balanced_and_neither_tvd_nor_monotone() {
        for Row { combination, properties, .. } in shallow_water_rows() {
            assert!(properties.well_balanced, "{combination}: it keeps a lake at rest");
            assert!(!properties.tvd, "{combination}: no system's scheme is proven TVD");
            assert!(!properties.monotone, "{combination}: nor monotone");
            let both = [Boundary::Periodic, Boundary::Outflow];
            assert_eq!(properties.boundaries, both, "{combination}: both boundaries");
            assert_eq!(combination.boundaries, "periodic and outflow", "{combination}: its name");
            let method = properties.method;
            let generic = select(&properties);
            assert!(generic.contains(&Check::LakeAtRest { method }), "{combination}: the lake");
            assert!(generic.contains(&Check::Admissible), "{combination}: positive depths");
            assert!(!generic.contains(&Check::TotalVariation { method }), "{combination}");
            assert!(!generic.contains(&Check::MaximumPrinciple { method }), "{combination}");
            let periodic = boundary_checks(&properties);
            assert_eq!(*periodic, [Check::TranslationInvariance], "{combination}: periodic");
            let exact = shallow_water_exact_checks(&properties);
            assert!(exact.contains(&ShallowWaterCheck::Outflow), "{combination}: outflow");
        }
    }

    // Goal: each shallow water row's Courant limit is the one its doc comment derives on the
    // linearised system, so a limit that is too high or too low fails. Method: as
    // `the_euler_courant_limits_match_their_derivations`, with the same fields at u − c, u and
    // u + c and c = 1. The bed changes no weight, and between two states over one bed the
    // hydrostatic solver is the one it is named after, whose dissipation on each field the doc
    // comment derives to be the same function of u, c and a as Euler's.
    #[test]
    fn the_shallow_water_courant_limits_match_their_derivations() {
        for Row { combination, properties, courant_limit } in shallow_water_rows() {
            let inner = combination.riemann_solver.strip_prefix("hydrostatic ");
            let solver = inner.expect("a shallow water row's solver is a hydrostatic one");
            let limits = limits_of_fields(properties.method, solver);
            let least = limits
                .iter()
                .copied()
                .fold(f64::INFINITY, |least: f64, limit| if limit < least { limit } else { least });
            assert_eq!(courant_limit.to_bits(), least.to_bits(), "{combination}: ν ≤ {least}");
            let expected: f64 = if properties.formal_order == 1 { 1.0 } else { 0.5 };
            assert_eq!(least.to_bits(), expected.to_bits(), "{combination}: 1 or ½");
        }
    }

    // Goal: hydrostatic HLLC has a public row for each scheme that hydrostatic HLLE has, seven in
    // all, and no other, with the same claims, so that what is checked of the one is checked of the
    // other. Method: each scheme of the table's rows with hydrostatic HLLE has one row with the
    // names of its components but the solver's; their properties are equal; and those select the
    // lake at rest, translation invariance and outflow, and no bound on a scalar.
    #[test]
    fn hydrostatic_hllc_has_a_public_row_for_every_scheme() {
        let mut found = 0;
        for hlle in TABLE.iter().filter(|row| row.combination.riemann_solver == "hydrostatic HLLE")
        {
            let combination =
                Combination { riemann_solver: "hydrostatic HLLC", ..hlle.combination };
            let mut rows =
                HYDROSTATIC_HLLC_ROWS.iter().filter(|row| row.combination == combination);
            let row = rows.next().expect("every scheme has a row with HLLC");
            assert!(rows.next().is_none(), "{combination} has one row");
            assert_eq!(row.properties, hlle.properties, "{combination} claims what HLLE's does");
            found += 1;
        }
        assert_eq!(found, 7, "donor cell, and three limiters times two integrators");
        assert_eq!(HYDROSTATIC_HLLC_ROWS.len(), found, "no other row");
        for Row { combination, properties, .. } in &HYDROSTATIC_HLLC_ROWS {
            assert_eq!(properties.system, System::ShallowWater, "{combination}: its system");
            assert!(properties.well_balanced, "{combination}: it keeps a lake at rest");
            let (method, generic) = (properties.method, select(properties));
            assert!(generic.contains(&Check::LakeAtRest { method }), "{combination}: the lake");
            assert!(
                !generic.contains(&Check::TotalVariation { method }),
                "{combination}: a system"
            );
            let periodic = boundary_checks(properties);
            assert_eq!(*periodic, [Check::TranslationInvariance], "{combination}: periodic");
            let exact = shallow_water_exact_checks(properties);
            assert!(exact.contains(&ShallowWaterCheck::Outflow), "{combination}: outflow");
        }
    }

    /// The dissipation of HLLC on a jump of `field` alone: HLLE's on a gravity wave, at u ± c, and
    /// upwind's |u| on the transverse velocity, at u.
    fn hllc_dissipation(field: Field) -> f64 {
        let Field { normal, speed } = field;
        if speed.to_bits() != normal.to_bits() {
            return field.dissipation("HLLE");
        }
        let upwind = normal.abs();
        assert!(upwind <= field.dissipation("HLLE"), "{field:?}: HLLE dissipates no less on v");
        upwind
    }

    // Goal: the Courant limits of the rows with hydrostatic HLLC are the ones their doc comments
    // derive on the linearised system, 1 for donor cell and ½ for PLM, and those over the number of
    // active axes, so a limit that is too high or too low fails. Method: as
    // `the_shallow_water_courant_limits_match_their_derivations`, on the same fields, but with the
    // dissipation of each flux by its own derivation: HLLE's on the gravity waves at u ± c, which
    // is |a| there, and upwind's |u| on v, at u. The least ν that keeps every weight non-negative
    // is the row's limit, bit for bit, and every v allows a larger one, so a gravity wave sets it.
    #[test]
    fn the_hydrostatic_hllc_courant_limits_match_their_derivations() {
        for row in &HYDROSTATIC_HLLC_ROWS {
            let Row { combination, properties, courant_limit } = row;
            let fields = Field::all();
            let limit_of = |field: &Field| {
                let (size, dissipation) = (field.speed.abs(), hllc_dissipation(*field));
                assert!(size <= dissipation, "{field:?}: no weight of a neighbour is < 0");
                let fastest = field.normal.abs() + 1.0;
                match properties.method {
                    Method::DonorCellForwardEuler => fastest / dissipation,
                    Method::Plm { .. } => fastest / (dissipation + size),
                }
            };
            let least = fields
                .iter()
                .map(limit_of)
                .fold(f64::INFINITY, |least: f64, limit| if limit < least { limit } else { least });
            assert_eq!(courant_limit.to_bits(), least.to_bits(), "{combination}: ν ≤ {least}");
            for field in
                fields.iter().filter(|field| field.speed.to_bits() == field.normal.to_bits())
            {
                assert!(limit_of(field) > least, "{combination}: {field:?}: v sets no limit");
            }
            let expected: f64 = if properties.formal_order == 1 { 1.0 } else { 0.5 };
            assert_eq!(least.to_bits(), expected.to_bits(), "{combination}: 1 or ½");
            for (axes, divided) in [(1, expected), (2, 0.5 * expected)] {
                let limit = row.courant_limit_for(axes);
                assert_eq!(limit.to_bits(), divided.to_bits(), "{combination}: {axes} axes");
            }
            assert!(COURANT_NUMBER < *courant_limit, "{combination}: the runs' ν is below");
        }
    }

    // Goal: every row's Courant limit lies in (0, 1], and the reference runs of its system step
    // below it, so the checks test each claim where the row makes it: advection at
    // `COURANT_NUMBER`, below M0b's limits, 1 for donor cell and ½ for PLM, the Euler and the
    // shallow water equations at the same ν and with the same limits, and Burgers' equation at
    // `BURGERS_COURANT_NUMBER`, below every Burgers row's. Method: compare each row's limit with
    // the runs' ν of its system, and each advection row's with its method's.
    #[test]
    fn every_row_keeps_its_claims_at_the_runs_courant_number() {
        for row in &TABLE {
            let combination = row.combination;
            let limit = row.courant_limit;
            assert!(limit > 0.0, "{combination} steps forward at ν = {limit}");
            assert!(limit <= 1.0, "{combination}: no row claims beyond ν = 1");
            let runs = match row.properties.system {
                System::Advection | System::Euler | System::ShallowWater => COURANT_NUMBER,
                System::Burgers => BURGERS_COURANT_NUMBER,
            };
            assert!(runs < limit, "{combination}: the runs' ν = {runs} is below {limit}");
            if row.properties.system == System::Advection {
                let expected: f64 = match row.properties.method {
                    Method::DonorCellForwardEuler => 1.0,
                    Method::Plm { .. } => 0.5,
                };
                assert_eq!(limit.to_bits(), expected.to_bits(), "{combination}: M0b's limit");
            }
        }
    }

    // Goal: the Courant limit for d active axes is what the derivation supports, the row's own over
    // d, for every row and every d its system has, and it keeps the 1D limit's bits. Method: with
    // L the row's limit and s = 1, the smallest weight of a bracket is L − dν up to a positive
    // factor, which must not be negative at the limit and must be a tenth above it; thirds are
    // rounded, so compare 3ν with L exactly in integers of the last place; and compare with the
    // limits written out.
    #[test]
    fn the_courant_limit_falls_with_the_active_axes() {
        let thirds = |limit: f64| {
            // m 2ᵉ with an integer m of 53 bits, whose triple is exact in `u64`.
            let whole = (limit.to_bits() & ((1 << 52) - 1)) | (1 << 52);
            let exponent = limit.to_bits() >> 52;
            (3 * whole, exponent)
        };
        for row in &TABLE {
            let (name, system) = (row.combination, row.properties.system);
            let written: &[f64] = match (system, row.properties.method) {
                (System::Euler, Method::DonorCellForwardEuler) => &[1.0, 0.5, 1.0 / 3.0],
                (System::Euler, Method::Plm { .. }) => &[0.5, 0.25, 1.0 / 6.0],
                (System::ShallowWater, Method::DonorCellForwardEuler) => &[1.0, 0.5],
                (System::ShallowWater, Method::Plm { .. }) => &[0.5, 0.25],
                (System::Advection | System::Burgers, _) => &[row.courant_limit],
            };
            for (axes, expected) in (1_u32..).zip(written) {
                let limit = row.courant_limit_for(axes);
                assert_eq!(limit.to_bits(), expected.to_bits(), "{name}: {axes} active axes");
                let weight = |courant: f64| row.courant_limit - f64::from(axes) * courant;
                assert!(weight(limit) >= 0.0, "{name}: no weight is negative at the limit");
                assert!(weight(1.1 * limit) < 0.0, "{name}: one is above it");
            }
            assert_eq!(row.courant_limit_for(1).to_bits(), row.courant_limit.to_bits(), "{name}");
        }
        for (limit, exponent) in [(1.0 / 3.0, 1021), (1.0 / 6.0, 1020)] {
            let (triple, found) = thirds(limit);
            assert_eq!(found, exponent, "{limit} lies between two powers of two");
            assert!(triple < 1 << 54, "{limit} is rounded down, so three times it stays below");
        }
    }

    // Goal: a number of active axes that a system does not have is refused, rather than given a
    // limit that nothing derives. Method: ask shallow water's first row for three.
    #[test]
    #[should_panic(expected = "Shallow runs with at most 2 active axes")]
    fn shallow_water_has_no_limit_for_three_active_axes() {
        let mut rows = TABLE.iter().filter(|row| row.properties.system == System::ShallowWater);
        let row = rows.next().expect("shallow water has rows");
        assert!(row.courant_limit_for(2) > 0.0, "two are fine");
        let limit = row.courant_limit_for(3);
        assert!(limit > 0.0, "not reached");
    }
}
